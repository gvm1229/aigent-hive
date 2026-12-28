//! Random orders of commands, connections and accidents on two to four computers, and a judge that
//! does not look at the rows. It knows only which command ran where and which earlier commands had
//! been delivered to that computer, and it checks the screen after every command.
//!
//! A port of `docs/research/shared-knowledge-columns-0.17.0/model.py`.

use super::*;

/// `splitmix64`: the same orders on every computer.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn below(&mut self, end: usize) -> usize {
        usize::try_from(self.next() % end as u64).unwrap()
    }

    fn percent(&mut self, chance: usize) -> bool {
        self.below(100) < chance
    }

    fn pick<T: Clone>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())].clone())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Did {
    Say { before: bool },
    End { by: Option<String> },
    Label { name: &'static str, value: u64 },
    Release,
    Erase,
    ErasePrivate,
    Name { column: String, name: String },
}

type Known = BTreeSet<usize>;

#[derive(Clone, Debug)]
struct Event {
    who: usize,
    column: String,
    fact: String,
    text: String,
    did: Did,
    private: bool,
    past: Known,
    /// The part of `past` that was about the project on the screen.
    shown: Known,
}

#[derive(Default)]
struct World {
    events: Vec<Event>,
    past: BTreeMap<usize, Known>,
    clouds: Vec<Shared>,
    /// What each version of a row or heading tells, by column and content.
    log: BTreeMap<(String, String), Known>,
    marks: BTreeMap<String, usize>,
    /// Texts and facts that reached a cloud.
    left: BTreeSet<String>,
    people: usize,
    tags: u64,
}

impl World {
    fn tag(&mut self) -> String {
        self.tags += 1;
        format!("{:016x}", Dice(self.tags).next())
    }

    fn name_of(&self, column: &str, known: &Known) -> String {
        known
            .iter()
            .rev()
            .find_map(|event| match &self.events[*event].did {
                Did::Name { column: of, name } if of == column => Some(name.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn note(&mut self, pc: &Pc, fact: &Fact, did: Did, private: bool) -> usize {
        let index = self.events.len();
        let past = self.past.entry(pc.who).or_default().clone();
        let here = self.name_of(&pc.columns.own, &past);
        let shown = past
            .iter()
            .copied()
            .filter(|event| self.name_of(&self.events[*event].column, &past) == here)
            .collect();
        self.events.push(Event {
            who: pc.who,
            column: pc.columns.own.clone(),
            fact: fact.id(),
            text: text_id(&fact.text),
            did,
            private,
            past,
            shown,
        });
        self.past.get_mut(&pc.who).unwrap().insert(index);
        index
    }

    /// Remember what the rows this computer writes tell, for whoever receives them.
    fn write_down(&mut self, pc: &Pc) {
        let past = &self.past[&pc.who];
        let own = std::iter::once(&pc.columns.own).chain(&pc.columns.earlier);
        for column in own {
            if let Some(heading) = pc.columns.shared.headings.get(column) {
                let key = version(column, heading);
                let told = past.iter().copied().filter(|event| {
                    matches!(&self.events[*event].did, Did::Name { column: of, .. } if of == column)
                });
                let told = told.collect();
                self.log.entry(key).or_insert(told);
            }
            for (fact, row) in pc.columns.shared.columns.get(column).into_iter().flatten() {
                let key = version(column, row);
                let told = past.iter().copied().filter(|index| {
                    let event = &self.events[*index];
                    event.who == pc.who && tells(row, fact, event)
                });
                let told = told.collect();
                self.log.entry(key).or_insert(told);
            }
        }
    }

    fn told_by(&self, shared: &Shared) -> Known {
        let mut told = Known::new();
        for (column, heading) in &shared.headings {
            told.extend(&self.log[&version(column, heading)]);
        }
        for (column, rows) in &shared.columns {
            for row in rows.values() {
                told.extend(&self.log[&version(column, row)]);
            }
        }
        told.extend(shared.marks.values().flatten().map(|mark| self.marks[mark]));
        told
    }

    /// A computer that lost its copy knows what it has not sent and what never left it.
    fn forget(&mut self, pc: &Pc) {
        let mut known = self.told_by(&pc.columns.shared);
        let mine = |index: &usize| {
            let event = &self.events[*index];
            let row = pc.columns.private.get(&event.fact);
            let kept = row.is_some_and(|row| tells(row, &event.fact, event));
            event.who == pc.who && event.private && kept
        };
        known.extend(self.past[&pc.who].iter().copied().filter(mine));
        self.past.insert(pc.who, known);
    }
}

fn version<T: Serialize>(column: &str, content: &T) -> (String, String) {
    (column.to_owned(), serde_json::to_string(content).unwrap())
}

/// Whether a row still holds what a command of its writer did.
fn tells(row: &Row, fact: &str, event: &Event) -> bool {
    let about = event.fact == fact;
    match &event.did {
        Did::Say { .. } => about && row.statement.is_some(),
        Did::End { by } => about && row.ended.contains_key(by.as_deref().unwrap_or(FORGOTTEN)),
        Did::Label { name, .. } => about && row.labels.contains_key(*name),
        Did::Release => (about && row.statement.is_some()) || row.ended.contains_key(&event.fact),
        _ => false,
    }
}

struct Pc {
    who: usize,
    truth: char,
    cloud: usize,
    columns: Columns,
    linked: bool,
    /// Current facts of the files, and which of them are private, before the first connection.
    files: BTreeMap<String, Fact>,
    private_files: BTreeSet<String>,
    backup: BTreeMap<String, Fact>,
    whole: Option<Columns>,
}

fn heading(name: &str) -> Heading {
    Heading {
        schema_version: COLUMN_SCHEMA_VERSION,
        n: 1,
        name: name.to_owned(),
        computer: "computer".to_owned(),
        repository: None,
    }
}

fn nothing() -> Fact {
    super::fact("-", "-")
}

impl Pc {
    fn new(world: &mut World, truth: char, cloud: usize, name: &str) -> Self {
        world.people += 1;
        let columns = Columns::new(heading(name), &mut || world.tag());
        let pc = Self {
            who: world.people,
            truth,
            cloud,
            columns,
            linked: false,
            files: BTreeMap::new(),
            private_files: BTreeSet::new(),
            backup: BTreeMap::new(),
            whole: None,
        };
        pc.note_name(world, name);
        world.write_down(&pc);
        pc
    }

    fn note_name(&self, world: &mut World, name: &str) {
        let column = self.columns.own.clone();
        let name = name.to_owned();
        world.note(self, &nothing(), Did::Name { column, name }, false);
    }

    fn refresh(&mut self) {
        if self.linked {
            let view = self.columns.view();
            let current = view.into_iter().filter(|(_, shown)| shown.is_current());
            self.files = current.map(|(id, shown)| (id, shown.fact)).collect();
        }
    }

    fn done(&mut self, world: &mut World) {
        world.write_down(self);
        self.refresh();
    }

    /// Commands need a copy of the columns; without one they connect first or change nothing.
    fn ready(&mut self, world: &mut World, online: bool) -> bool {
        !self.linked || !self.columns.is_lost() || (online && self.sync(world, None))
    }

    fn say(&mut self, world: &mut World, fact: &Fact, private: bool, online: bool) {
        if !self.ready(world, online) {
            let refused = self.columns.say(fact, private, &mut || world.tag());
            assert_eq!(refused, Err(Refusal::NoCopy));
            return;
        }
        let id = fact.id();
        if !self.linked {
            if private {
                self.private_files.insert(id.clone());
            }
            self.files.insert(id, fact.clone());
            return;
        }
        let stays = private || self.columns.is_private(&id);
        if self.columns.say(fact, private, &mut || world.tag()).is_ok() {
            world.note(self, fact, Did::Say { before: false }, stays);
            self.done(world);
        }
    }

    fn end(&mut self, world: &mut World, fact: &Fact, by: Option<&Fact>, online: bool) {
        if !self.ready(world, online) {
            return;
        }
        let id = fact.id();
        if !self.linked {
            self.files.remove(&id);
            return;
        }
        let by = by.map(Fact::id);
        let private = self.columns.is_private(&id)
            || by.as_ref().is_some_and(|by| self.columns.is_private(by));
        if self.columns.end(&id, by.as_deref()).is_ok() {
            world.note(self, fact, Did::End { by }, private);
            self.done(world);
        }
    }

    fn label(&mut self, world: &mut World, fact: &Fact, name: &'static str, value: u64) {
        let id = fact.id();
        if !self.linked || !self.ready(world, true) {
            return;
        }
        let private = self.columns.is_private(&id);
        let stored = label_value(value);
        let made = self
            .columns
            .label(&id, name, stored, &mut || world.tag())
            .is_ok();
        if made {
            world.note(self, fact, Did::Label { name, value }, private);
            self.done(world);
        }
    }

    fn release(&mut self, world: &mut World, fact: &Fact) {
        if self.linked && self.ready(world, true) && self.columns.release(&fact.id()).is_ok() {
            world.note(self, fact, Did::Release, false);
            self.done(world);
        }
    }

    fn erase(&mut self, world: &mut World, fact: &Fact) {
        let id = fact.id();
        if !self.linked || !self.sync(world, None) || !self.columns.view().contains_key(&id) {
            return;
        }
        let text = text_id(&fact.text);
        if self.columns.is_shared(&id) {
            let event = world.note(self, fact, Did::Erase, false);
            let mark = world.tag();
            world.marks.insert(mark.clone(), event);
            let marks = &mut world.clouds[self.cloud].marks;
            marks.entry(text.clone()).or_default().insert(mark.clone());
            self.columns.erased(&text, mark);
            self.sync(world, None);
        } else {
            self.columns.erase_private(&text);
            world.note(self, fact, Did::ErasePrivate, false);
            self.done(world);
        }
    }

    /// `broken`: sending breaks off, and the answer to what arrived is lost.
    fn sync(&mut self, world: &mut World, broken: Option<&mut Dice>) -> bool {
        if !self.linked {
            return false;
        }
        let here = self.files.iter();
        let here = here.filter(|(id, _)| !self.columns.is_private(id));
        let here = here.map(|(_, fact)| fact.clone()).collect::<Vec<_>>();
        let cloud = world.clouds[self.cloud].clone();
        let unsent = self.columns.unsent.clone();
        let before = self.columns.own.clone();
        let own = |columns: &Columns| columns.shared.columns.get(&columns.own).cloned();
        if self.columns.receive(&cloud, &here, &mut || world.tag()) {
            assert_ne!(self.columns.own, before);
            let name = self.columns.name().to_owned();
            self.note_name(world, &name);
            for (id, row) in own(&self.columns).unwrap_or_default() {
                let statement = row.statement.as_ref();
                if statement.is_some_and(|said| said.before) && !unsent.contains(&id) {
                    self.note_before(world, &statement.unwrap().fact);
                }
            }
        }
        world.write_down(self);
        let told = world.told_by(&self.columns.shared);
        world.past.get_mut(&self.who).unwrap().extend(told);
        self.refresh();
        let mut send = self.columns.to_send(&cloud);
        if let Some(dice) = broken {
            for rows in send.columns.values_mut() {
                rows.retain(|_, _| dice.percent(50));
            }
            self.arrive(world, &send);
            return false;
        }
        self.arrive(world, &send);
        self.columns.confirm(&send);
        true
    }

    fn arrive(&self, world: &mut World, send: &Shared) {
        world.left.extend(send.columns.values().flat_map(|rows| {
            let facts = rows.keys().cloned();
            let reasons = rows.values().flat_map(|row| row.ended.keys().cloned());
            facts.chain(reasons).collect::<Vec<_>>()
        }));
        let cloud = &mut world.clouds[self.cloud];
        cloud.marks_from(send);
        cloud.merge(send);
        cloud.drop_erased();
    }

    fn note_before(&self, world: &mut World, fact: &Fact) {
        world.note(self, fact, Did::Say { before: true }, false);
    }

    /// Facts that are here without a command.
    fn join(&mut self, world: &mut World, here: &[Fact]) {
        let had = |columns: &Columns, id: &str| {
            let row = columns.shared.row(&columns.own, id);
            row.and_then(Row::tag).map(str::to_owned)
        };
        let before = here.iter().map(|fact| had(&self.columns, &fact.id()));
        let before = before.collect::<Vec<_>>();
        self.columns.join(here, &mut || world.tag());
        for (fact, before) in here.iter().zip(before) {
            if had(&self.columns, &fact.id()) != before {
                self.note_before(world, fact);
            }
        }
        self.done(world);
    }

    fn link(&mut self, world: &mut World) {
        let files = std::mem::take(&mut self.files);
        self.linked = true;
        self.sync(world, None);
        let (private, public): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|(id, _)| self.private_files.contains(id));
        let public = public.into_iter().map(|(_, fact)| fact).collect::<Vec<_>>();
        self.join(world, &public);
        for (_, fact) in private {
            self.columns.keep_private(&fact, &mut || world.tag());
            world.note(self, &fact, Did::Say { before: false }, true);
        }
        self.done(world);
        self.sync(world, None);
    }

    fn rename(&mut self, world: &mut World, name: &str) {
        if self.sync(world, None) {
            let known = &world.past[&self.who];
            let cloud = world.told_by(&world.clouds[self.cloud]);
            assert!(cloud.is_subset(known), "renamed without a true preview");
            let also = self.columns.earlier.clone();
            self.columns.rename(name, &also);
            let own = std::iter::once(&self.columns.own).chain(&also);
            for column in own.cloned().collect::<Vec<_>>() {
                let name = name.to_owned();
                world.note(self, &nothing(), Did::Name { column, name }, false);
            }
            self.done(world);
            self.sync(world, None);
        }
    }
}

fn label_value(value: u64) -> Value {
    if value == 0 {
        Value::Null
    } else {
        Value::String(format!("2027-01-{value:02}"))
    }
}

/// What a screen has to show.
struct Promise {
    current: bool,
    reasons: BTreeSet<Option<String>>,
    labels: BTreeMap<&'static str, BTreeSet<u64>>,
    before: bool,
}

/// Whether a private command left its computer later. An ending goes along only when its reason
/// may be known too.
fn is_free(world: &World, known: &Known, event: &Event, index: usize) -> bool {
    let release = |fact: &str| {
        known.iter().copied().find(|other| {
            let other = &world.events[*other];
            other.did == Did::Release && other.who == event.who && other.fact == fact
        })
    };
    let by = match &event.did {
        Did::End { by } => by.as_deref(),
        _ => None,
    };
    if by.is_some_and(|by| release(by).is_some_and(|at| at > index)) {
        return true;
    }
    let Some(at) = release(&event.fact).filter(|at| *at > index) else {
        return false;
    };
    let (Did::End { .. }, Some(by)) = (&event.did, by) else {
        return true;
    };
    let past = &world.events[at].past;
    let erased = past.iter().copied().filter(|other| {
        let other = &world.events[*other];
        other.did == Did::Erase
            && past.iter().any(|said| {
                world.events[*said].fact == by && world.events[*said].text == other.text
            })
    });
    let erased = erased.collect::<Known>();
    past.iter().any(|other| {
        let other = &world.events[*other];
        let public = matches!(other.did, Did::Say { .. }) && !other.private;
        other.fact == by && (public || other.did == Did::Release) && erased.is_subset(&other.past)
    })
}

fn promise(world: &World, pc: &Pc) -> BTreeMap<String, Promise> {
    let known = &world.past[&pc.who];
    let here = world.name_of(&pc.columns.own, known);
    let free = |index: usize| is_free(world, known, &world.events[index], index);
    let marks = |event: &Event| {
        let same = |other: &usize| {
            world.events[*other].did == Did::Erase && world.events[*other].text == event.text
        };
        known.iter().copied().filter(same).collect::<Known>()
    };
    let events = known.iter().copied().filter(|index| {
        let event = &world.events[*index];
        let seen = !event.private || event.who == pc.who || free(*index);
        let deleted = matches!(event.did, Did::Say { .. } | Did::Label { .. })
            && event.private
            && event.who == pc.who
            && !free(*index)
            && known.range(*index..).any(|later| {
                let later = &world.events[*later];
                later.did == Did::ErasePrivate && later.who == pc.who && later.text == event.text
            });
        seen && !deleted
            && marks(event).is_subset(&event.past)
            && world.name_of(&event.column, known) == here
    });
    let mut facts = BTreeMap::<&str, Vec<usize>>::new();
    for index in events {
        let fact = world.events[index].fact.as_str();
        facts.entry(fact).or_default().push(index);
    }
    let is_said = |index: &usize| matches!(world.events[*index].did, Did::Say { .. });
    facts.retain(|_, events| events.iter().any(is_said));
    let judged = facts.iter().map(|(fact, events)| {
        let is_before = |index: usize| world.events[index].did == (Did::Say { before: true });
        let said = events.iter().copied().filter(|index| is_said(index));
        let said = said.collect::<Vec<_>>();
        let latest = said.iter().copied().filter(|index| {
            !said.iter().any(|later| {
                let event = &world.events[*later];
                event.who == world.events[*index].who
                    && event.past.contains(index)
                    && (is_before(*index) || !is_before(*later))
            })
        });
        let latest = latest.collect::<Vec<_>>();
        let mut reasons = BTreeSet::new();
        let mut covered = Known::new();
        for index in events {
            let event = &world.events[*index];
            if let Did::End { by } = &event.did {
                let holds = |by: &String| by != fact && facts.contains_key(by.as_str());
                if by.as_ref().is_none_or(holds) {
                    reasons.insert(by.clone());
                    covered.extend(&event.shown);
                }
            }
        }
        let open = latest
            .iter()
            .any(|index| !covered.contains(index) && !is_before(*index));
        let mut labels = BTreeMap::new();
        for name in [EXPIRES_AT, "subject"] {
            let set = events
                .iter()
                .copied()
                .filter_map(|index| match &world.events[index].did {
                    Did::Label { name: of, value } if *of == name => Some((index, *value)),
                    _ => None,
                });
            let set = set.collect::<Vec<_>>();
            let last = set.iter().filter(|(index, _)| {
                !set.iter()
                    .any(|(other, _)| world.events[*other].shown.contains(index))
            });
            let last = last.map(|(_, value)| *value).collect::<BTreeSet<_>>();
            let latest = last.iter().copied().max_by_key(|date| (*date == 0, *date));
            if let Some(latest) = latest {
                let one = BTreeSet::from([latest]);
                labels.insert(name, if name == EXPIRES_AT { one } else { last });
            }
        }
        let promise = Promise {
            current: reasons.is_empty() || open,
            reasons,
            labels,
            before: latest.iter().any(|index| {
                let who = world.events[*index].who;
                let own = said.iter().filter(|said| world.events[**said].who == who);
                own.copied().all(is_before) && said.len() > own_count(world, &said, who)
            }),
        };
        ((*fact).to_owned(), promise)
    });
    judged.collect()
}

fn own_count(world: &World, said: &[usize], who: usize) -> usize {
    let own = said.iter().filter(|said| world.events[**said].who == who);
    own.count()
}

/// Whether no reason leads on to a current or forgotten fact, and one leads back.
fn in_ring(fact: &str, promise: &BTreeMap<String, Promise>) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![fact.to_owned()];
    let mut back = false;
    while let Some(other) = next.pop() {
        let judged = &promise[&other];
        if judged.reasons.contains(&None) || (other != fact && judged.current) {
            return false;
        }
        if seen.insert(other) {
            let reasons = judged.reasons.iter().flatten();
            back |= judged.reasons.contains(&Some(fact.to_owned()));
            next.extend(reasons.cloned());
        }
    }
    back
}

/// Judge one screen now.
fn look(world: &World, pc: &Pc) -> Vec<String> {
    if !pc.linked || pc.columns.is_lost() {
        return Vec::new();
    }
    let promise = promise(world, pc);
    let view = pc.columns.view();
    let mut wrong = Vec::new();
    let mut found = |what: &str, fact: &Fact| wrong.push(format!("{what}: {}", fact.text));
    for (id, shown) in &view {
        let Some(want) = promise.get(id) else {
            found("shows what nobody here said", &shown.fact);
            continue;
        };
        if shown.is_current() && !want.current && !in_ring(id, &promise) {
            found("an ended fact is back", &shown.fact);
        }
        if !shown.is_current() && want.current {
            found("a current fact is ended", &shown.fact);
        }
        let mut path = BTreeSet::new();
        let mut at = Some(id.as_str());
        while let Some(fact) = at.filter(|fact| *fact != FORGOTTEN) {
            let next = view.get(fact);
            if next.is_none() || !path.insert(fact) {
                found("replaced by nothing", &shown.fact);
                break;
            }
            at = next.and_then(|shown| shown.ended_by.as_deref());
        }
        for (name, allowed) in &want.labels {
            let value = shown.labels.get(*name);
            if !allowed
                .iter()
                .any(|allowed| value == Some(&label_value(*allowed)))
            {
                found("a newer value is ignored", &shown.fact);
            }
        }
        if want.before && !shown.unknown_author {
            found("an unknown author is not listed", &shown.fact);
        }
    }
    for (id, want) in &promise {
        if want.current && !view.contains_key(id) {
            wrong.push(format!("a fact disappeared: {id}"));
        }
    }
    wrong
}

fn judge(world: &World, pcs: &[Pc]) -> Vec<String> {
    let mut wrong = pcs
        .iter()
        .flat_map(|pc| look(world, pc))
        .collect::<Vec<_>>();
    let shared = |pc: &Pc| {
        let mut columns = pc.columns.clone();
        columns.private.clear();
        columns.view()
    };
    for pair in pcs.windows(2) {
        if pair[0].columns.shared != pair[1].columns.shared {
            wrong.push("the copies differ".to_owned());
        }
        if pair[0].columns.name() == pair[1].columns.name() && shared(&pair[0]) != shared(&pair[1])
        {
            wrong.push("the screens differ".to_owned());
        }
    }
    let public = |fact: &str| {
        world.events.iter().any(|event| {
            let said = matches!(event.did, Did::Say { .. }) && !event.private;
            event.fact == fact && (said || event.did == Did::Release)
        })
    };
    let private = world.events.iter().filter(|event| event.private);
    for event in private.filter(|event| matches!(event.did, Did::Say { .. })) {
        if !public(&event.fact) && world.left.contains(&event.fact) {
            wrong.push("private knowledge was sent".to_owned());
        }
    }
    for cloud in &world.clouds {
        for text in cloud.marks.keys() {
            let mut same = world.events.iter().filter(|event| event.text == *text);
            if !same.any(|event| public(&event.fact)) {
                wrong.push("the number of a private text was sent".to_owned());
            }
        }
    }
    let cloud = &world.clouds[pcs[0].cloud];
    for row in cloud.columns.values().flat_map(Column::values) {
        let erased = world.events.iter().enumerate();
        let erased = erased.filter(|(_, event)| event.did == Did::Erase && event.text == row.text);
        let erased = erased.map(|(index, _)| index).collect::<Known>();
        let knows = |event: &Event| event.text == row.text && erased.is_subset(&event.past);
        if !erased.is_empty() && !world.events.iter().any(knows) {
            wrong.push("erased text is in the cloud".to_owned());
        }
    }
    wrong
}

fn settle(world: &mut World, pcs: &mut [Pc]) {
    for _ in 0..4 {
        for pc in pcs.iter_mut() {
            pc.sync(world, None);
        }
    }
}

#[allow(clippy::too_many_lines)] // One branch per thing that can happen.
fn step(world: &mut World, pcs: &mut [Pc], at: usize, dice: &mut Dice, count: &mut usize) {
    let newest = world.clouds.len() - 1;
    let online = dice.percent(70);
    let pc = &mut pcs[at];
    let current = pc.files.values().cloned().collect::<Vec<_>>();
    let some = dice.pick(&current);
    match (dice.below(100), some) {
        (0..=21, old) => {
            *count += 1;
            let fact = if dice.percent(75) {
                let text = format!("{}{count}", pc.truth);
                super::fact(&format!("t{}", dice.below(3)), &text)
            } else {
                let text = format!("same{}", dice.below(2));
                super::fact(&format!("t{}", dice.below(2)), &text)
            };
            pc.say(world, &fact, dice.percent(15), online);
            if let Some(old) = old.filter(|old| *old != fact && dice.percent(45)) {
                pc.end(world, &old, Some(&fact), online);
            }
        }
        (22..=28, Some(old)) => {
            let other = dice.pick(&current).filter(|other| *other != old);
            if let Some(other) = other {
                pc.end(world, &old, Some(&other), online);
            }
        }
        (29..=33, Some(old)) => pc.end(world, &old, None, online),
        (34..=37, Some(again)) => {
            pc.say(world, &again, false, online);
            if dice.percent(50) {
                pc.label(world, &again, EXPIRES_AT, dice.next() % 28);
            }
        }
        (38..=42, Some(fact)) => {
            let name = if dice.percent(50) {
                EXPIRES_AT
            } else {
                "subject"
            };
            pc.label(world, &fact, name, dice.next() % 28);
        }
        (43..=45, Some(fact)) => pc.erase(world, &fact),
        (46..=47, _) => {
            let private = pc.columns.private.values();
            let private = private.filter_map(|row| Some(row.statement.as_ref()?.fact.clone()));
            let private = private.collect::<Vec<_>>();
            if let Some(fact) = dice.pick(&private) {
                pc.release(world, &fact);
            }
        }
        (48, Some(fact)) => pc.say(world, &fact, true, online),
        (49..=50, _) => {
            let public = pc.files.iter();
            let public = public
                .filter(|(id, _)| !pc.columns.is_private(id) && !pc.private_files.contains(*id));
            pc.backup = public
                .map(|(id, fact)| (id.clone(), fact.clone()))
                .collect();
        }
        (51..=52, _) if pc.linked && !pc.columns.is_lost() => {
            pc.sync(world, None);
            let backup = pc.backup.values().cloned().collect::<Vec<_>>();
            pc.join(world, &backup);
        }
        (53..=54, _) if pc.linked => {
            pc.columns.lose_copy();
            world.forget(pc);
        }
        (55, _) if pc.linked && !pc.columns.is_lost() => pc.whole = Some(pc.columns.clone()),
        (56..=57, _) if pc.linked && !pc.columns.has_unsent() => {
            // An old copy of the folder comes back. Private facts and marks have files of their own.
            let whole = pc.whole.take().filter(|whole| whole.own == pc.columns.own);
            if let Some(mut whole) = whole {
                whole.private = pc.columns.private.clone();
                whole.shared.marks = pc.columns.shared.marks.clone();
                whole.unsent.clear();
                pc.columns = whole;
                pc.columns.drop_erased();
                pc.refresh();
                pc.sync(world, None);
            }
        }
        (58, _) if pc.linked && !pc.columns.has_unsent() && !pc.columns.is_lost() => {
            // Installed again, with nothing or with the knowledge files of a backup.
            let name = pc.columns.name().to_owned();
            let mut again = Pc::new(world, pc.truth, pc.cloud, &name);
            if dice.percent(50) {
                again.files = std::mem::take(&mut pc.backup);
            }
            again.columns.earlier.clone_from(&pc.columns.earlier);
            again.columns.earlier.insert(pc.columns.own.clone());
            again.link(world);
            pcs[at] = again;
        }
        (59, _) if pc.linked && newest == 0 => {
            world.clouds.push(Shared::default());
            if dice.percent(70) {
                pc.sync(world, None);
            }
            pc.cloud = 1;
            pc.sync(world, None);
        }
        (60..=62, _) if pc.linked && pc.cloud != newest => {
            if dice.percent(70) {
                pc.sync(world, None);
            }
            pc.cloud = newest;
            pc.sync(world, None);
        }
        (63..=67, _) => {
            pc.sync(world, Some(dice));
        }
        _ => {
            pc.sync(world, None);
        }
    }
}

fn run(seed: u64) -> Vec<String> {
    let mut dice = Dice(seed);
    let mut world = World {
        clouds: vec![Shared::default()],
        ..World::default()
    };
    let who = dice
        .pick(&["PP", "PPP", "PQ", "PPQ", "PQQ", "PPQQ"])
        .unwrap();
    let mut pcs = who
        .chars()
        .map(|truth| Pc::new(&mut world, truth, 0, "app"))
        .collect::<Vec<_>>();
    let joins = pcs.iter().map(|_| 4 + dice.below(20)).collect::<Vec<_>>();
    let mut count = 0;
    for now in 0..60 {
        for (pc, joins) in pcs.iter_mut().zip(&joins) {
            if *joins == now && !pc.linked {
                pc.link(&mut world);
            }
        }
        let at = dice.below(pcs.len());
        step(&mut world, &mut pcs, at, &mut dice, &mut count);
        let wrong = look(&world, &pcs[at]);
        if !wrong.is_empty() {
            return wrong;
        }
    }
    let newest = world.clouds.len() - 1;
    for pc in &mut pcs {
        if !pc.linked {
            pc.link(&mut world);
        }
        pc.cloud = newest;
    }
    settle(&mut world, &mut pcs);
    let mut wrong = judge(&world, &pcs);
    // Take the two projects apart, or let everybody follow to a new name.
    let one = who.chars().all(|truth| truth == 'P');
    for pc in pcs.iter_mut().filter(|pc| one || pc.truth == 'Q') {
        pc.rename(&mut world, "new");
        let current = pc.files.values().cloned().collect::<Vec<_>>();
        if let Some(fact) = dice.pick(&current).filter(|_| dice.percent(50)) {
            pc.end(&mut world, &fact, None, true);
        }
        wrong.extend(look(&world, pc));
    }
    settle(&mut world, &mut pcs);
    wrong.extend(judge(&world, &pcs));
    let before = world.clouds[newest].clone();
    settle(&mut world, &mut pcs);
    if before != world.clouds[newest] {
        wrong.push("the columns never settle".to_owned());
    }
    wrong
}

/// `HIVE_COLUMN_ORDERS=first..last` runs others, for a longer search.
#[test]
fn random_orders_keep_the_promise() {
    let orders = std::env::var("HIVE_COLUMN_ORDERS").ok();
    let orders = orders.as_deref().and_then(|orders| orders.split_once(".."));
    let (first, last) = orders.map_or((0, 400), |(first, last)| {
        (first.parse().unwrap(), last.parse().unwrap())
    });
    let wrong = (first..last)
        .filter_map(|seed| {
            let wrong = run(seed);
            (!wrong.is_empty()).then(|| format!("{seed}: {}", wrong.join(", ")))
        })
        .collect::<Vec<_>>();
    assert!(
        wrong.is_empty(),
        "{} of {} orders:\n{}",
        wrong.len(),
        last - first,
        wrong.join("\n")
    );
}
