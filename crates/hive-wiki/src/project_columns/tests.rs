use super::*;

mod random_orders;

fn fact(topic: &str, text: &str) -> Fact {
    Fact {
        topic: topic.to_owned(),
        text: text.to_owned(),
        kind: ClaimKind::Decision,
        status: AssertionStatus::UserStated,
        visibility: RagVisibility::ProjectPrivate,
        scan: None,
    }
}

fn x() -> Fact {
    fact("a", "x")
}

/// Computers that share clouds. Files are what the screen showed last.
struct Desk {
    clouds: Vec<Shared>,
    pcs: Vec<(Columns, usize)>,
    tags: u64,
}

fn random(tags: &mut u64) -> String {
    *tags += 1;
    format!("{:04x}", tags.wrapping_mul(40_503) & 0xffff)
}

impl Desk {
    /// Computers whose folder is named `app`, connected to one cloud.
    fn new(count: usize) -> Self {
        let mut desk = Self {
            clouds: vec![Shared::default()],
            pcs: Vec::new(),
            tags: 0,
        };
        for _ in 0..count {
            desk.connect(0, &[]);
        }
        desk
    }

    /// One more computer with these facts in its files. Returns its number.
    fn connect(&mut self, cloud: usize, files: &[Fact]) -> usize {
        let heading = Heading {
            schema_version: COLUMN_SCHEMA_VERSION,
            n: 1,
            name: "app".to_owned(),
            id: String::new(),
            saw: BTreeSet::new(),
            computer: "computer".to_owned(),
            repository: None,
        };
        let columns = Columns::new(heading, &mut || random(&mut self.tags));
        self.pcs.push((columns, cloud));
        let pc = self.pcs.len() - 1;
        self.sync(pc);
        let Self { pcs, tags, .. } = self;
        pcs[pc].0.join(files, &mut || random(tags));
        self.sync(pc);
        pc
    }

    fn receive(&mut self, pc: usize) -> bool {
        let files = self.current(pc);
        let Self { clouds, pcs, tags } = self;
        let (columns, cloud) = &mut pcs[pc];
        columns.receive(&clouds[*cloud], &files, &mut || random(tags))
    }

    /// Returns what arrived; the computer does not know it yet.
    fn send(&mut self, pc: usize) -> Shared {
        let (columns, cloud) = &self.pcs[pc];
        let cloud = &mut self.clouds[*cloud];
        let send = columns.to_send(cloud);
        cloud.merge(&send);
        cloud.drop_erased();
        send
    }

    fn sync(&mut self, pc: usize) {
        self.receive(pc);
        let sent = self.send(pc);
        self.pcs[pc].0.confirm(&sent);
        assert!(!self.pcs[pc].0.has_unsent());
    }

    fn sync_all(&mut self) {
        for _ in 0..3 {
            for pc in 0..self.pcs.len() {
                self.sync(pc);
            }
        }
    }

    fn say(&mut self, pc: usize, said: &Fact) -> Result<(), Refusal> {
        let Self { pcs, tags, .. } = self;
        pcs[pc].0.say(said, false, &mut || random(tags))
    }

    fn say_private(&mut self, pc: usize, said: &Fact) -> Result<(), Refusal> {
        let Self { pcs, tags, .. } = self;
        pcs[pc].0.say(said, true, &mut || random(tags))
    }

    fn forget(&mut self, pc: usize, ended: &Fact) -> Result<(), Refusal> {
        self.pcs[pc].0.end(&ended.id(), None)
    }

    fn replace(&mut self, pc: usize, old: &Fact, new: &Fact) {
        self.say(pc, new).unwrap();
        self.pcs[pc].0.end(&old.id(), Some(&new.id())).unwrap();
    }

    fn label(&mut self, pc: usize, of: &Fact, name: &str, value: Value) {
        let Self { pcs, tags, .. } = self;
        let columns = &mut pcs[pc].0;
        columns
            .label(&of.id(), name, value, &mut || random(tags))
            .unwrap();
    }

    /// Erase a shared text. The command connects first and again at its end.
    fn erase(&mut self, pc: usize, text: &str) {
        self.sync(pc);
        let mark = random(&mut self.tags);
        let (columns, cloud) = &mut self.pcs[pc];
        let marks = &mut self.clouds[*cloud].marks;
        marks.entry(text_id(text)).or_default().insert(mark.clone());
        columns.erased(&text_id(text), mark);
        self.sync(pc);
    }

    fn rename(&mut self, pc: usize, name: &str) {
        self.sync(pc);
        let Self { pcs, tags, .. } = self;
        let columns = &mut pcs[pc].0;
        let earlier = columns.earlier.clone();
        columns.rename(name, &earlier, &mut || random(tags));
        self.sync(pc);
    }

    fn current(&self, pc: usize) -> Vec<Fact> {
        let view = self.pcs[pc].0.view().into_values();
        view.filter(Shown::is_current)
            .map(|shown| shown.fact)
            .collect()
    }

    /// The texts on the screen, in order.
    fn screen(&self, pc: usize) -> Vec<String> {
        let mut texts = self.current(pc);
        texts.sort_by(|left, right| left.text.cmp(&right.text));
        texts.into_iter().map(|fact| fact.text).collect()
    }

    fn assert_screens(&self, expected: &[&[&str]]) {
        for (pc, expected) in expected.iter().enumerate() {
            assert_eq!(self.screen(pc), *expected, "computer {pc}");
        }
    }

    fn rows_in_cloud(&self, cloud: usize) -> usize {
        self.clouds[cloud].columns.values().map(Column::len).sum()
    }
}

#[test]
fn an_ending_covers_only_what_it_saw() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.forget(1, &x()).unwrap();
    desk.say(0, &x()).unwrap();
    desk.sync(0);
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
}

#[test]
fn a_private_answer_hides_only_what_it_saw() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    let own = fact("a", "own");
    desk.say_private(1, &own).unwrap();
    desk.pcs[1].0.end(&x().id(), Some(&own.id())).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["own"]]);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["own", "x"]]);
}

#[test]
fn a_replacement_of_a_replacement_leaves_only_the_last() {
    let mut desk = Desk::new(2);
    let days = ["friday", "monday", "tuesday"].map(|day| fact("day", day));
    desk.say(0, &days[0]).unwrap();
    desk.replace(0, &days[0], &days[1]);
    desk.replace(0, &days[1], &days[2]);
    desk.sync_all();
    desk.assert_screens(&[&["tuesday"], &["tuesday"]]);
}

#[test]
fn opposite_tidying_keeps_one_for_everybody() {
    let mut desk = Desk::new(2);
    let y = fact("a", "y");
    desk.say(0, &x()).unwrap();
    desk.say(0, &y).unwrap();
    desk.sync_all();
    desk.pcs[0].0.end(&x().id(), Some(&y.id())).unwrap();
    desk.pcs[1].0.end(&y.id(), Some(&x().id())).unwrap();
    desk.sync_all();
    desk.connect(0, &[]);
    assert_eq!(desk.screen(0).len(), 1);
    assert_eq!(desk.screen(0), desk.screen(1));
    assert_eq!(desk.screen(0), desk.screen(2));
}

#[test]
fn the_same_words_are_one_fact_with_two_authors() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    assert_eq!(desk.rows_in_cloud(0), 1, "received knowledge goes up again");
    desk.say(1, &x()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
    assert_eq!(desk.rows_in_cloud(0), 2);
    desk.rename(0, "other");
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
}

#[test]
fn a_value_changed_later_wins_and_dates_set_apart_keep_the_later() {
    let mut desk = Desk::new(3);
    let date = |desk: &Desk, pc: usize| {
        let view = desk.pcs[pc].0.view();
        view[&x().id()].labels[EXPIRES_AT].clone()
    };
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.label(1, &x(), EXPIRES_AT, "2027-01-30".into());
    desk.sync_all();
    desk.label(0, &x(), EXPIRES_AT, "2027-01-20".into());
    desk.sync_all();
    assert_eq!(date(&desk, 1), "2027-01-20", "it saw the older date");
    desk.label(1, &x(), EXPIRES_AT, "2027-01-05".into());
    desk.label(2, &x(), EXPIRES_AT, "2027-01-07".into());
    desk.sync_all();
    assert_eq!(date(&desk, 0), "2027-01-07");
    desk.label(0, &x(), EXPIRES_AT, "2027-02-01".into());
    desk.label(2, &x(), EXPIRES_AT, Value::Null);
    desk.sync_all();
    assert!(
        (0..3).all(|pc| date(&desk, pc).is_null()),
        "no date is the latest"
    );
}

#[test]
fn a_later_computer_sees_everything_and_brings_what_is_current() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    desk.sync(0);
    let old = desk.connect(0, &[x(), fact("a", "old")]);
    desk.sync_all();
    desk.assert_screens(&[&["old", "x"], &["old", "x"]]);
    let view = desk.pcs[old].0.view();
    assert!(view[&x().id()].unknown_author, "both had it before");
    assert!(!view[&fact("a", "old").id()].unknown_author);
}

#[test]
fn files_of_an_old_backup_undo_neither_a_forgetting_nor_an_erasure() {
    let mut desk = Desk::new(2);
    let y = fact("a", "y");
    desk.say(0, &x()).unwrap();
    desk.say(0, &y).unwrap();
    desk.sync_all();
    desk.forget(1, &x()).unwrap();
    desk.sync(1);
    desk.erase(1, "y");
    desk.connect(0, &[x(), y.clone()]);
    desk.sync_all();
    desk.assert_screens(&[&[], &[], &[]]);
    let cloud = &desk.clouds[0].columns;
    assert!(!cloud.values().any(|rows| rows.contains_key(&y.id())));
    desk.say(1, &y).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["y"], &["y"], &["y"]]);
}

#[test]
fn an_import_does_not_undo_the_own_forgetting() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.forget(0, &x()).unwrap();
    desk.pcs[0]
        .0
        .join(&[x()], &mut || unreachable!("nothing new"));
    desk.sync_all();
    desk.assert_screens(&[&[], &[]]);
}

#[test]
fn another_project_keeps_the_same_sentence_after_the_two_are_taken_apart() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    desk.forget(0, &x()).unwrap();
    desk.sync(0);
    let diary = desk.connect(0, &[x()]);
    desk.sync_all();
    desk.rename(diary, "diary");
    desk.sync_all();
    desk.assert_screens(&[&[], &["x"]]);
}

#[test]
fn taking_two_projects_apart_returns_what_the_other_ended() {
    let mut desk = Desk::new(2);
    let (shop, diary) = (fact("a", "shop"), fact("a", "diary"));
    desk.say(0, &shop).unwrap();
    desk.sync_all();
    desk.replace(1, &shop, &diary);
    desk.sync_all();
    desk.assert_screens(&[&["diary"], &["diary"]]);
    desk.rename(1, "diary");
    desk.sync_all();
    desk.assert_screens(&[&["shop"], &["diary"]]);
}

#[test]
fn both_computers_take_the_same_new_name() {
    let mut desk = Desk::new(2);
    let (friday, monday) = (fact("day", "friday"), fact("day", "monday"));
    desk.say(0, &friday).unwrap();
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.replace(1, &friday, &monday);
    desk.forget(1, &x()).unwrap();
    desk.sync_all();
    desk.rename(1, "Shop");
    desk.rename(0, "  shop ");
    desk.sync_all();
    desk.assert_screens(&[&["monday"], &["monday"]]);
}

#[test]
fn private_knowledge_never_leaves() {
    let mut desk = Desk::new(2);
    let own = fact("a", "own");
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.say_private(1, &own).unwrap();
    desk.pcs[1].0.end(&x().id(), Some(&own.id())).unwrap();
    desk.label(1, &own, "subject", "secret".into());
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["own"]]);
    let sent = serde_json::to_string(&desk.clouds).unwrap();
    for trace in [own.id(), text_id("own"), "own".into(), "secret".into()] {
        assert!(!sent.contains(&format!("\"{trace}\"")), "{trace}");
    }
    desk.pcs[1].0.erase_private(&text_id("own"));
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
    assert!(desk.clouds[0].marks.is_empty());
}

#[test]
fn deleting_a_private_text_keeps_what_was_ended_about_the_same_words() {
    let mut desk = Desk::new(1);
    let (own, same) = (fact("a", "own"), fact("b", "x"));
    desk.say(0, &x()).unwrap();
    desk.say_private(0, &own).unwrap();
    desk.pcs[0].0.end(&x().id(), Some(&own.id())).unwrap();
    desk.say_private(0, &same).unwrap();
    desk.pcs[0].0.erase_private(&text_id("x"));
    desk.assert_screens(&[&["own"]]);
}

#[test]
fn releasing_takes_along_what_it_ended_and_nothing_else() {
    let mut desk = Desk::new(2);
    let (one, two) = (fact("a", "one"), fact("a", "two"));
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.say_private(1, &one).unwrap();
    desk.say_private(1, &two).unwrap();
    desk.pcs[1].0.end(&one.id(), Some(&two.id())).unwrap();
    desk.pcs[1].0.end(&x().id(), Some(&two.id())).unwrap();
    desk.pcs[1].0.release(&two.id()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["two"], &["two"]]);
    assert!(!serde_json::to_string(&desk.clouds)
        .unwrap()
        .contains(&one.id()));
    assert_eq!(desk.pcs[1].0.release(&two.id()), Err(Refusal::NotHere));
}

#[test]
fn shared_knowledge_cannot_become_private_even_without_an_answer() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    assert_eq!(desk.say_private(0, &x()), Err(Refusal::AlreadyShared));
    desk.receive(0);
    desk.send(0);
    assert!(desk.pcs[0].0.has_unsent(), "the answer was lost");
    assert_eq!(desk.say_private(0, &x()), Err(Refusal::AlreadyShared));
    desk.sync_all();
    assert_eq!(desk.say_private(1, &x()), Err(Refusal::AlreadyShared));
    desk.assert_screens(&[&["x"], &["x"]]);
}

#[test]
fn an_erasure_reaches_every_copy_of_the_text() {
    let mut desk = Desk::new(3);
    desk.say(0, &x()).unwrap();
    desk.say(0, &fact("b", "x")).unwrap();
    let Desk { pcs, tags, .. } = &mut desk;
    pcs[2].0.keep_private(&x(), &mut || random(tags));
    desk.sync(0);
    desk.sync(1);
    desk.erase(1, "x");
    desk.sync_all();
    desk.assert_screens(&[&[], &[], &[]]);
    assert_eq!(desk.rows_in_cloud(0), 0);
    for (columns, _) in &desk.pcs {
        assert!(!serde_json::to_string(columns).unwrap().contains("\"x\""));
    }
}

#[test]
fn two_erasures_leave_two_marks() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.erase(0, "x");
    desk.say(0, &x()).unwrap();
    desk.sync(0);
    let phone = desk.clouds.len();
    desk.clouds.push(Shared::default());
    let other = desk.connect(phone, &[]);
    desk.say(other, &x()).unwrap();
    desk.erase(other, "x");
    desk.say(other, &x()).unwrap();
    desk.sync(other);
    desk.pcs.iter_mut().for_each(|pc| pc.1 = phone);
    desk.sync_all();
    desk.assert_screens(&[&[], &[], &[]]);
    assert_eq!(desk.clouds[phone].marks[&text_id("x")].len(), 2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"], &["x"]]);
}

#[test]
fn an_erased_text_does_not_come_back_through_another_cloud() {
    for order in [[0, 1, 2], [1, 0, 2], [1, 2, 0], [2, 1, 0]] {
        let mut desk = Desk::new(3);
        desk.say(1, &x()).unwrap();
        desk.sync_all();
        // Only the first computer knows; the others were off.
        desk.erase(0, "x");
        desk.clouds.push(Shared::default());
        for pc in order {
            desk.pcs[pc].1 = 1;
            desk.sync(pc);
        }
        desk.sync_all();
        desk.assert_screens(&[&[], &[], &[]]);
        assert_eq!(desk.rows_in_cloud(1), 0, "{order:?}");
    }
}

#[test]
fn another_cloud_keeps_every_column_and_the_newer_row() {
    let mut desk = Desk::new(2);
    let z = fact("a", "z");
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.forget(1, &x()).unwrap();
    desk.say(1, &z).unwrap();
    desk.sync(1);
    // The first computer has an older copy of the second column.
    desk.clouds.push(Shared::default());
    desk.pcs[0].1 = 1;
    desk.sync(0);
    desk.assert_screens(&[&["x"]]);
    desk.pcs[1].1 = 1;
    desk.sync_all();
    desk.assert_screens(&[&["z"], &["z"]]);
}

#[test]
fn headings_changed_twice_at_once_agree() {
    let mut desk = Desk::new(2);
    let column = desk.pcs[0].0.own.clone();
    desk.sync_all();
    for (pc, name) in ["shop", "store"].into_iter().enumerate() {
        let heading = desk.pcs[pc].0.shared.headings.get_mut(&column).unwrap();
        heading.n += 1;
        let before = std::mem::replace(&mut heading.id, name.to_owned());
        heading.saw.insert(before);
        name.clone_into(&mut heading.name);
    }
    desk.sync_all();
    let name = |pc: usize| desk.pcs[pc].0.shared.headings[&column].name.clone();
    assert_eq!(name(0), name(1));
}

#[test]
fn without_a_copy_nothing_is_written() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.forget(0, &x()).unwrap();
    desk.sync_all();
    let kept = desk.pcs[0].0.own.clone();
    desk.pcs[0].0.lose_copy();
    assert_eq!(desk.say(0, &x()), Err(Refusal::NoCopy));
    assert_eq!(desk.forget(0, &x()), Err(Refusal::NoCopy));
    assert_eq!(
        desk.pcs[0].0.to_send(&Shared::default()),
        Shared::default(),
        "half a copy is not sent"
    );
    desk.sync(0);
    assert_ne!(desk.pcs[0].0.own, kept, "a new column");
    assert!(desk.pcs[0].0.earlier().contains(&kept));
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
}

#[test]
fn unsent_rows_survive_a_lost_copy() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.forget(0, &x()).unwrap();
    desk.say(0, &fact("a", "y")).unwrap();
    desk.pcs[0].0.lose_copy();
    desk.sync_all();
    desk.assert_screens(&[&["y"], &["y"]]);
}

#[test]
fn a_lost_copy_and_another_cloud_keep_the_files() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    desk.sync(0);
    let files = desk.current(0);
    desk.clouds.push(Shared::default());
    let Desk { clouds, pcs, tags } = &mut desk;
    let columns = &mut pcs[0].0;
    columns.lose_copy();
    columns.receive(&clouds[1], &files, &mut || random(tags));
    desk.pcs[0].1 = 1;
    desk.sync_all();
    desk.assert_screens(&[&["x"]]);
}

#[test]
fn an_old_copy_of_the_folder_goes_on_in_a_new_column() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    let old = desk.pcs[0].0.clone();
    for _ in 0..3 {
        desk.forget(0, &x()).unwrap();
        desk.say(0, &x()).unwrap();
    }
    desk.forget(0, &x()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&[], &[]]);
    desk.pcs[0].0 = old.clone();
    assert!(desk.receive(0));
    desk.sync_all();
    desk.assert_screens(&[&[], &[]]);
    // The same, with a command before the next connection.
    desk.pcs[0].0 = old;
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
}

#[test]
fn what_was_said_again_and_ended_stays_ended_in_a_new_column() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.say(0, &x()).unwrap();
    desk.forget(0, &x()).unwrap();
    // The cloud still has the first statement, in the column that is given up now.
    desk.pcs[0].0.lose_copy();
    desk.sync_all();
    desk.assert_screens(&[&[], &[]]);
}

#[test]
fn a_command_during_a_transfer_still_waits_to_be_sent() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    let sent = desk.send(0);
    desk.forget(0, &x()).unwrap();
    desk.pcs[0].0.confirm(&sent);
    assert!(desk.pcs[0].0.has_unsent());
    // Only what was kept as not sent survives this.
    desk.pcs[0].0.lose_copy();
    desk.sync_all();
    desk.assert_screens(&[&[], &[]]);
}

#[test]
fn a_changed_value_remembers_what_its_older_form_saw() {
    let mut desk = Desk::new(2);
    let date = |desk: &Desk| {
        let view = desk.pcs[0].0.view();
        view[&x().id()].labels[EXPIRES_AT].clone()
    };
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.label(1, &x(), EXPIRES_AT, "2027-03-01".into());
    desk.sync_all();
    desk.label(0, &x(), EXPIRES_AT, "2027-02-01".into());
    desk.sync_all();
    desk.rename(1, "elsewhere");
    desk.sync_all();
    desk.label(0, &x(), EXPIRES_AT, "2027-01-01".into());
    desk.rename(1, "app");
    desk.sync_all();
    assert_eq!(date(&desk), "2027-01-01");
}

#[test]
fn a_ring_keeps_one_of_its_own_facts() {
    let mut ids = (0..64)
        .map(|n| fact("a", &n.to_string()))
        .collect::<Vec<_>>();
    ids.sort_by_key(Fact::id);
    // The smallest fact is only replaced by one of the ring; it must not come back instead.
    let [outside, one, two] = [&ids[0], &ids[1], &ids[2]];
    let mut desk = Desk::new(2);
    for said in [outside, one, two] {
        desk.say(0, said).unwrap();
    }
    desk.sync_all();
    desk.pcs[0].0.end(&outside.id(), Some(&one.id())).unwrap();
    desk.pcs[0].0.end(&one.id(), Some(&two.id())).unwrap();
    desk.pcs[1].0.end(&two.id(), Some(&one.id())).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&[&one.text], &[&one.text]]);
}

#[test]
fn a_fact_that_left_the_screen_takes_no_command() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    assert_eq!(desk.forget(1, &x()), Err(Refusal::NotHere));
    let end = desk.pcs[0].0.end(&x().id(), Some(&fact("a", "y").id()));
    assert_eq!(end, Err(Refusal::NotHere));
    desk.assert_screens(&[&["x"], &[]]);
}

#[test]
fn names_that_look_the_same_are_the_same() {
    // The same Korean name as Windows and as macOS store it.
    let (windows, mac) = (
        "한글 앱",
        "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af} 앱",
    );
    assert_ne!(windows, mac);
    assert_eq!(project_name(windows), project_name(mac));
    assert_eq!(project_name("  My   App "), project_name("my app"));
    assert_ne!(project_name("my-app"), project_name("my app"));
}

#[test]
fn a_row_keeps_its_form() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    desk.label(0, &x(), EXPIRES_AT, "2026-12-31".into());
    desk.forget(0, &x()).unwrap();
    desk.sync(0);
    let columns = &desk.pcs[0].0;
    let row = &columns.shared.columns[&columns.own][&x().id()];
    let text = serde_json::to_string(row).unwrap();
    assert_eq!(serde_json::from_str::<Row>(&text).unwrap(), *row);
    let value = serde_json::to_value(row).unwrap();
    let names = value.as_object().unwrap().keys().collect::<Vec<_>>();
    let expected = ["ended", "labels", "schema_version", "statements", "text"];
    assert_eq!(names, expected, "empty parts are left out");
    let mut unknown = value;
    unknown["later"] = 1.into();
    assert!(serde_json::from_value::<Row>(unknown).is_err());
    let kept = serde_json::to_string(columns).unwrap();
    assert_eq!(serde_json::from_str::<Columns>(&kept).unwrap(), *columns);
}

#[test]
fn the_two_files_make_the_same_state_and_one_alone_is_a_lost_copy() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.say(1, &fact("a", "y")).unwrap();
    desk.sync_all();
    desk.erase(1, "y");
    desk.sync_all();
    desk.say(0, &fact("a", "unsent")).unwrap();
    desk.say_private(0, &fact("a", "own")).unwrap();
    let columns = desk.pcs[0].0.clone();
    let (kept, copy) = columns.parts();
    let copy = copy.clone();
    assert_eq!(Columns::from_parts(kept.clone(), Some(copy)), columns);
    let alone = Columns::from_parts(kept, None);
    let mut lost = columns;
    lost.lose_copy();
    assert_eq!(alone, lost);
}

#[test]
fn a_folder_from_a_backup_does_not_bring_back_what_was_forgotten() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    let backup = desk.pcs[0].clone();
    desk.forget(0, &x()).unwrap();
    desk.sync_all();
    desk.pcs[0] = backup;
    // More changes than the forgotten row had, so counting them would not notice.
    desk.label(0, &x(), EXPIRES_AT, "2027-01-01".into());
    desk.label(0, &x(), EXPIRES_AT, "2027-01-02".into());
    assert!(desk.receive(0));
    desk.sync_all();
    desk.assert_screens(&[&[], &[]]);
}

#[test]
fn two_copies_of_a_folder_lose_nothing() {
    // The tags decide which of two rows with the same count wins, so try many.
    for start in 0..40 {
        let mut desk = Desk::new(2);
        desk.tags += start * 100;
        desk.say(0, &x()).unwrap();
        desk.sync_all();
        let copy = desk.pcs[0].clone();
        desk.pcs.push(copy);
        desk.say(0, &x()).unwrap();
        desk.forget(2, &x()).unwrap();
        desk.sync_all();
        desk.assert_screens(&[&["x"], &["x"], &["x"]]);
        assert_ne!(desk.pcs[0].0.own(), desk.pcs[2].0.own());
        let split = desk.pcs.iter().map(|(columns, _)| columns.split().len());
        let split = split.collect::<Vec<_>>();
        assert_eq!(split, [0, 0, 1], "only the later one moves on, {start}");
        // From here on each writes its own column.
        desk.forget(0, &x()).unwrap();
        desk.sync_all();
        desk.assert_screens(&[&[], &[], &[]]);
    }
}

#[test]
fn a_folder_from_a_backup_does_not_bring_back_erased_text() {
    let (gone, own) = (fact("a", "gone words"), fact("b", "own words"));
    let mut desk = Desk::new(2);
    desk.say(0, &gone).unwrap();
    desk.say_private(0, &own).unwrap();
    desk.sync_all();
    let backup = desk.pcs[0].clone();
    desk.erase(1, &gone.text);
    desk.sync_all();
    desk.pcs[0] = backup;
    desk.label(0, &gone, EXPIRES_AT, "2027-01-01".into());
    desk.say(0, &gone).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&[&own.text], &[]]);
    let cloud = serde_json::to_string(&desk.clouds[0]).unwrap();
    assert!(!cloud.contains(&gone.text) && !cloud.contains(&own.text));
    assert!(!serde_json::to_string(&desk.pcs[0].0)
        .unwrap()
        .contains(&gone.text));
}

#[test]
fn a_lost_answer_and_another_cloud_are_no_copy() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    for day in 1..4 {
        // It arrived, but the answer did not; then work goes on.
        desk.send(0);
        desk.label(0, &x(), EXPIRES_AT, format!("2027-01-0{day}").into());
        assert!(!desk.receive(0));
    }
    desk.sync(0);
    desk.clouds.push(Shared::default());
    for (cloud, day) in [(1, 5), (0, 6), (1, 7), (0, 8)] {
        desk.pcs[0].1 = cloud;
        // This cloud has the rows of some time ago.
        assert!(!desk.receive(0), "cloud {cloud}");
        desk.forget(0, &x()).unwrap();
        desk.say(0, &x()).unwrap();
        desk.label(0, &x(), EXPIRES_AT, format!("2027-01-0{day}").into());
        desk.sync(0);
    }
    assert!(desk.pcs[0].0.earlier().is_empty());
}

#[test]
fn a_copy_follows_a_new_name_and_keeps_its_own() {
    // One copy changed the name: the other goes along, or its folder would be empty.
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    desk.sync(0);
    let copy = desk.pcs[0].clone();
    desk.pcs.push(copy.clone());
    desk.rename(0, "diary");
    desk.say(1, &fact("b", "y")).unwrap();
    desk.sync_all();
    assert_eq!(desk.pcs[1].0.name(), "diary");
    assert!(desk.pcs[1].0.earlier().is_empty(), "its column stays");
    desk.assert_screens(&[&["x", "y"], &["x", "y"]]);
    // A folder from a backup made before the change is the same case.
    desk.pcs[0] = copy.clone();
    desk.sync_all();
    desk.assert_screens(&[&["x", "y"], &["x", "y"]]);

    // Both changed it: each keeps its own.
    let mut desk = Desk::new(1);
    let copy = desk.pcs[0].clone();
    desk.pcs.push(copy);
    for (pc, name) in ["diary", "shop"].into_iter().enumerate() {
        let Desk { pcs, tags, .. } = &mut desk;
        let columns = &mut pcs[pc].0;
        columns.rename(name, &BTreeSet::new(), &mut || random(tags));
    }
    desk.sync_all();
    let names = [desk.pcs[0].0.name(), desk.pcs[1].0.name()];
    assert_eq!(names, ["diary", "shop"]);
    assert_eq!(desk.pcs[1].0.split(), desk.pcs[1].0.earlier());
}

#[test]
fn a_backup_and_another_cloud_do_not_bring_back_what_was_forgotten() {
    for changes in 1..=2 {
        for start in 0..40 {
            let mut desk = Desk::new(2);
            desk.tags += start * 100;
            desk.say(0, &x()).unwrap();
            desk.sync_all();
            let backup = desk.pcs[0].clone();
            desk.forget(0, &x()).unwrap();
            desk.sync_all();
            desk.pcs[0] = backup;
            for day in 0..changes {
                desk.label(0, &x(), EXPIRES_AT, format!("2027-01-1{day}").into());
            }
            // The new cloud knows nothing the folder could be compared with.
            desk.clouds.push(Shared::default());
            desk.pcs[0].1 = 1;
            desk.sync(0);
            desk.pcs[1].1 = 1;
            desk.sync_all();
            desk.assert_screens(&[&[], &[]]);
        }
    }
}

#[test]
fn two_copies_that_send_at_once_lose_nothing_even_without_their_records() {
    for start in 0..40 {
        let mut desk = Desk::new(2);
        desk.tags += start * 100;
        desk.say(0, &x()).unwrap();
        desk.sync_all();
        let copy = desk.pcs[0].clone();
        desk.pcs.push(copy);
        desk.forget(0, &x()).unwrap();
        desk.label(2, &x(), EXPIRES_AT, "2027-01-01".into());
        for pc in [0, 2] {
            assert!(!desk.receive(pc));
        }
        for pc in [0, 2] {
            let sent = desk.send(pc);
            desk.pcs[pc].0.confirm(&sent);
        }
        for pc in [0, 2] {
            desk.pcs[pc].0.lose_copy();
        }
        desk.sync_all();
        desk.assert_screens(&[&[], &[], &[]]);
    }
}

#[test]
fn rows_come_together_in_any_order() {
    let base = |desk: &mut Desk| {
        desk.say(0, &x()).unwrap();
        desk.label(0, &x(), "subject", "base".into());
        desk.sync(0);
    };
    let mut desk = Desk::new(1);
    base(&mut desk);
    let copy = desk.pcs[0].clone();
    desk.pcs.extend([copy.clone(), copy]);
    desk.say(0, &x()).unwrap();
    desk.label(0, &x(), EXPIRES_AT, "2027-01-01".into());
    desk.forget(1, &x()).unwrap();
    desk.label(1, &x(), EXPIRES_AT, Value::Null);
    desk.say(2, &x()).unwrap();
    desk.label(2, &x(), "subject", "two".into());
    let own = desk.pcs[0].0.own.clone();
    let row = |pc: usize| desk.pcs[pc].0.shared.row(&own, &x().id()).unwrap();
    let [a, b, c] = [row(0), row(1), row(2)];
    let all = a.join(b).join(c);
    for other in [a.join(&b.join(c)), c.join(a).join(b), b.join(c).join(a)] {
        assert_eq!(other, all);
    }
    assert_eq!(all.join(a), all);
    for one in [a, b, c] {
        assert!(all.covers(one) && !one.covers(&all));
    }
    assert_eq!(all.statements.len(), 2, "both new statements count");
    assert_eq!(
        all.labels[EXPIRES_AT].latest(EXPIRES_AT),
        Some(&Value::Null),
        "no date is the latest"
    );
    assert_eq!(all.labels["subject"].latest("subject"), Some(&"two".into()));
}

#[test]
fn a_copy_that_met_another_cloud_keeps_its_rows() {
    // Both copies are up to date in their own cloud before they meet.
    for start in 0..40 {
        let mut desk = Desk::new(1);
        desk.tags += start * 100;
        desk.say(0, &x()).unwrap();
        desk.sync(0);
        let copy = desk.pcs[0].clone();
        desk.pcs.push(copy);
        desk.clouds.push(desk.clouds[0].clone());
        desk.pcs[1].1 = 1;
        desk.say(0, &x()).unwrap();
        desk.forget(1, &x()).unwrap();
        desk.sync_all();
        desk.pcs[1].1 = 0;
        desk.sync_all();
        desk.assert_screens(&[&["x"], &["x"]]);
    }
}

#[test]
fn an_older_statement_of_a_copy_stays_ended() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    let copy = desk.pcs[0].clone();
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    // The computer that forgets it sees only the later statement as the latest.
    desk.forget(1, &x()).unwrap();
    desk.sync_all();
    desk.pcs.push(copy);
    desk.label(2, &x(), EXPIRES_AT, "2027-01-01".into());
    desk.sync_all();
    desk.assert_screens(&[&[], &[], &[]]);
}

#[test]
fn rows_of_many_copies_come_together_in_any_order() {
    // Copies of one folder change one row, also after some of them came together.
    for seed in 0..300_u64 {
        let mut dice = seed;
        let mut next = |end: usize| {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(dice >> 33).unwrap() % end
        };
        let mut desk = Desk::new(1);
        desk.tags += seed * 50;
        desk.say(0, &x()).unwrap();
        desk.sync(0);
        let own = desk.pcs[0].0.own.clone();
        let copy = desk.pcs[0].clone();
        desk.pcs.extend(std::iter::repeat_n(copy, 3));
        for _ in 0..12 {
            let pc = next(4);
            match next(6) {
                0 | 1 => {
                    let date = format!("2027-01-{:02}", next(28) + 1);
                    if desk.current(pc).contains(&x()) {
                        desk.label(pc, &x(), EXPIRES_AT, date.into());
                    }
                }
                2 => desk.say(pc, &x()).unwrap(),
                3 => drop(desk.forget(pc, &x())),
                _ => {
                    let other = desk.pcs[next(4)].0.shared.clone();
                    desk.pcs[pc].0.shared.merge(&other);
                }
            }
        }
        let rows = desk
            .pcs
            .iter()
            .map(|(columns, _)| columns.shared.row(&own, &x().id()).unwrap());
        let rows = rows.collect::<Vec<_>>();
        let [a, b, c, d] = rows[..] else { panic!() };
        let all = a.join(b).join(c).join(d);
        let others = [
            d.join(c).join(b).join(a),
            a.join(&b.join(&c.join(d))),
            b.join(d).join(&a.join(c)),
            all.join(b).join(&all),
        ];
        for other in others {
            assert_eq!(other, all, "{seed}");
        }
        for one in rows {
            assert!(all.covers(one), "{seed}");
            assert!(!one.covers(&all) || *one == all, "{seed}");
        }
    }
}

#[test]
fn not_even_the_number_of_an_erased_private_text_leaves() {
    let mut desk = Desk::new(2);
    let (gone, next) = (fact("a", "gone words"), fact("a", "next words"));
    desk.say_private(0, &gone).unwrap();
    desk.say_private(0, &next).unwrap();
    desk.pcs[0].0.end(&gone.id(), Some(&next.id())).unwrap();
    desk.pcs[0].0.erase_private(&text_id(&gone.text));
    desk.pcs[0].0.release(&next.id()).unwrap();
    desk.sync_all();
    let cloud = serde_json::to_string(&desk.clouds[0]).unwrap();
    for hidden in [gone.id(), text_id(&gone.text), gone.text] {
        assert!(!cloud.contains(&hidden), "{hidden}");
    }
    desk.assert_screens(&[&["next words"], &["next words"]]);
}

#[test]
fn copies_that_each_miss_an_erasure_do_not_bring_the_words_back() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    let own = desk.pcs[0].0.own.clone();
    let row = desk.pcs[0].0.shared.row(&own, &x().id()).unwrap();
    let knowing = |mark: &str| Row {
        knows: BTreeSet::from([mark.to_owned()]),
        ..row.clone()
    };
    let (one, two) = (knowing("1"), knowing("2"));
    assert_eq!(one.join(&two), two.join(&one));
    let marks = BTreeSet::from(["1".to_owned(), "2".to_owned()]);
    let mut all = Shared::default();
    all.marks.insert(text_id(&x().text), marks);
    assert!(!all.is_alive(&one) && !all.is_alive(&two));
    assert!(!all.is_alive(&one.join(&two)), "together they know no more");
}

#[test]
fn a_copy_that_knows_an_erasure_wins_whole() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    let own = desk.pcs[0].0.own.clone();
    let old = desk.pcs[0].0.shared.row(&own, &x().id()).unwrap().clone();
    let mut new = Row::new(&old.text);
    new.knows.insert("mark".to_owned());
    for (one, two) in [(&old, &new), (&new, &old)] {
        assert_eq!(one.join(two), new, "the erased words are gone");
    }
}

#[test]
fn a_hidden_value_stays_here_unless_it_left_before() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    desk.label(0, &x(), "subject", "a secret".into());
    let hides = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains("secret");
    let own = desk.pcs[0].0.own.clone();
    let left = |columns: &Columns| {
        let row = columns.shared.row(&own, &x().id()).unwrap();
        row.labels["subject"].set.len()
    };
    let before = desk.pcs[0].0.clone();
    desk.pcs[0].0.seal(Some(&before), &hides);
    assert_eq!(left(&desk.pcs[0].0), 1, "cannot be called back");
    desk.pcs[0].0.seal(None, &hides);
    assert_eq!(left(&desk.pcs[0].0), 0);
}

#[test]
fn an_ending_covers_every_statement_of_joined_copies() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    let own = desk.pcs[0].0.own.clone();
    let mut other = desk.pcs[0].0.shared.clone();
    let row = other.columns.get_mut(&own).unwrap().get_mut(&x().id());
    let statements = &mut row.unwrap().statements;
    let (_, said) = statements.pop_first().unwrap();
    statements.insert("other".to_owned(), said);
    desk.sync(0);
    desk.clouds[0].merge(&other);
    desk.sync(1);
    desk.assert_screens(&[&["x"], &["x"]]);
    desk.forget(1, &x()).unwrap();
    desk.assert_screens(&[&["x"], &[]]);
}

#[test]
fn what_arrived_before_the_copy_was_lost_is_not_sent_twice() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    // It arrived, but the answer of the cloud did not.
    desk.send(0);
    desk.pcs[0].0.lose_copy();
    desk.sync_all();
    desk.assert_screens(&[&["x"]]);
    assert_eq!(desk.rows_in_cloud(0), 1);
}

#[test]
fn releasing_adds_to_what_the_own_column_says_already() {
    let mut desk = Desk::new(1);
    desk.say(0, &x()).unwrap();
    desk.label(0, &x(), "subject", "old".into());
    let columns = &mut desk.pcs[0].0;
    let own = columns.own.clone();
    let public = columns.shared.row(&own, &x().id()).unwrap().clone();
    let mut private = public.clone();
    let (_, said) = private.statements.pop_first().unwrap();
    private.statements.insert("new".to_owned(), said);
    let saw = BTreeSet::new();
    let set = BTreeMap::from([("later".to_owned(), "new".into())]);
    private
        .labels
        .insert("subject".to_owned(), Values { set, saw });
    private.labels.insert("other".to_owned(), Values::default());
    columns.private.insert(x().id(), private);
    columns.release(&x().id()).unwrap();
    let row = columns.shared.row(&own, &x().id()).unwrap();
    assert!(row.covers(&public), "nothing said before is lost");
    assert_eq!(row.statements.len(), 1, "the new words replace the old");
    assert_eq!(row.labels["subject"].latest("subject"), Some(&"new".into()));
}

/// Connect a computer that lost its copy of the columns to a new, empty cloud.
fn lose_everything_but_the_folder(desk: &mut Desk, pc: usize) {
    desk.clouds.push(Shared::default());
    desk.pcs[pc].1 = desk.clouds.len() - 1;
    desk.pcs[pc].0.lose_copy();
    desk.sync(pc);
}

#[test]
fn a_released_fact_ends_what_it_replaced_even_when_that_comes_later() {
    let mut desk = Desk::new(2);
    let own = fact("a", "own");
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.say_private(1, &own).unwrap();
    desk.pcs[1].0.end(&x().id(), Some(&own.id())).unwrap();
    lose_everything_but_the_folder(&mut desk, 1);
    desk.pcs[1].0.release(&own.id()).unwrap();
    desk.sync(1);
    let cloud = serde_json::to_string(&desk.clouds[1]).unwrap();
    assert!(!cloud.contains(&x().id()), "nobody shares it here yet");
    desk.pcs[0].1 = 1;
    desk.sync_all();
    desk.assert_screens(&[&["own"], &["own"]]);
}

#[test]
fn a_released_fact_stays_replaced_when_the_reason_comes_later() {
    let mut desk = Desk::new(2);
    let own = fact("a", "own");
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.say_private(1, &own).unwrap();
    desk.pcs[1].0.end(&own.id(), Some(&x().id())).unwrap();
    lose_everything_but_the_folder(&mut desk, 1);
    desk.pcs[1].0.release(&own.id()).unwrap();
    desk.sync(1);
    let cloud = serde_json::to_string(&desk.clouds[1]).unwrap();
    assert!(!cloud.contains(&x().id()), "nobody shares it here yet");
    desk.pcs[0].1 = 1;
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
}

#[test]
fn an_ending_stays_here_while_its_reason_is_private_here() {
    let mut desk = Desk::new(2);
    let own = fact("a", "own");
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.say_private(1, &own).unwrap();
    desk.pcs[1].0.end(&x().id(), Some(&own.id())).unwrap();
    // Another computer shares the same words; the mark on this one still counts.
    desk.say(0, &own).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["own", "x"], &["own"]]);
}

#[test]
fn releasing_does_not_tell_of_a_reason_that_is_still_private() {
    let mut desk = Desk::new(2);
    let reason = fact("a", "reason");
    desk.say_private(1, &x()).unwrap();
    desk.say_private(1, &reason).unwrap();
    desk.pcs[1].0.end(&x().id(), Some(&reason.id())).unwrap();
    desk.pcs[1].0.release(&x().id()).unwrap();
    desk.sync_all();
    let cloud = serde_json::to_string(&desk.clouds[0]).unwrap();
    assert!(!cloud.contains(&reason.id()));
    desk.assert_screens(&[&["x"], &["reason"]]);
}

#[test]
fn releasing_takes_along_the_older_statements_of_the_fact() {
    let mut desk = Desk::new(2);
    desk.say_private(0, &x()).unwrap();
    let copy = desk.pcs[0].clone();
    desk.say_private(0, &x()).unwrap();
    desk.pcs[0].0.release(&x().id()).unwrap();
    desk.sync_all();
    desk.forget(1, &x()).unwrap();
    desk.sync_all();
    // The copy of the folder has only the older statement, and it was forgotten as well.
    desk.pcs.push(copy);
    desk.pcs[2].0.release(&x().id()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&[], &[], &[]]);
}

#[test]
fn releasing_takes_along_what_was_known_of_erasures() {
    let mut desk = Desk::new(2);
    desk.say(0, &x()).unwrap();
    desk.sync_all();
    desk.erase(0, "x");
    desk.sync_all();
    desk.say_private(0, &x()).unwrap();
    desk.pcs[0].0.release(&x().id()).unwrap();
    desk.sync_all();
    desk.assert_screens(&[&["x"], &["x"]]);
}
