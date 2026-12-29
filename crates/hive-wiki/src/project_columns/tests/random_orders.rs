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
    Say {
        before: bool,
    },
    End {
        by: Option<String>,
    },
    Label {
        name: &'static str,
        value: u64,
    },
    Release,
    Erase,
    ErasePrivate,
    Name {
        column: String,
        name: String,
    },
    /// Earlier commands about a fact went along into a new column. Those in `only` never came to
    /// stay in the older one.
    Move {
        of: Known,
        only: Known,
    },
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
    /// By computer that began as a copy: the commands its folder already held as its own.
    inherited: BTreeMap<usize, Known>,
    /// Columns that two folders had at some time.
    copied: BTreeSet<String>,
}

impl World {
    fn tag(&mut self) -> String {
        self.tags += 1;
        format!("{:016x}", Dice(self.tags).next())
    }

    /// Whether the folder of `who` ran the command, before or after it was copied.
    fn is_own(&self, who: usize, index: usize) -> bool {
        self.events[index].who == who
            || self
                .inherited
                .get(&who)
                .is_some_and(|own| own.contains(&index))
    }

    /// Another folder that holds `columns` and knows `past`, as `who` did then.
    fn copy(&mut self, who: usize, columns: &Columns, past: &Known) -> usize {
        self.people += 1;
        let own = past.iter().copied();
        let own = own.filter(|index| self.is_own(who, *index)).collect();
        self.inherited.insert(self.people, own);
        self.past.insert(self.people, past.clone());
        self.copied.insert(columns.own.clone());
        self.people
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

    /// The columns of the project on the screen whose row has the statement; the private one is "".
    fn places(&self, pc: &Pc, known: &Known, index: usize) -> BTreeSet<&str> {
        let release = |index: usize| {
            let event = &self.events[index];
            known.iter().copied().find(|at| {
                let release = &self.events[*at];
                release.did == Did::Release
                    && release.fact == event.fact
                    && self.is_own(release.who, index)
            })
        };
        // A private statement has the private row until its release puts it into a column.
        let event = &self.events[index];
        let at = if event.private {
            release(index)
        } else {
            Some(index)
        };
        let mut places = BTreeSet::new();
        let mut left = false;
        for moved in known.iter().map(|index| &self.events[*index]) {
            if let Did::Move { of, only } = &moved.did {
                if of.contains(&index) && moved.fact == event.fact {
                    places.insert(moved.column.as_str());
                    left |= only.contains(&index);
                }
            }
        }
        // Another copy may have released it; the private row of this folder stays all the same.
        let own = self.is_own(pc.who, index);
        let let_go = at.is_some_and(|at| self.is_own(pc.who, at));
        if event.private && own && !let_go {
            places.insert("");
        }
        let column = at.map_or("", |at| self.events[at].column.as_str());
        if !left || self.is_there(pc, index, column, &event.fact) {
            places.insert(column);
        }
        let here = self.name_of(&pc.columns.own, known);
        places.retain(|column| column.is_empty() || self.name_of(column, known) == here);
        places
    }

    /// Whether the row of this column, as the computer has it, tells of the command.
    fn is_there(&self, pc: &Pc, index: usize, column: &str, fact: &str) -> bool {
        let row = pc.columns.shared.row(column, fact);
        row.is_some_and(|row| match self.log.get(&version(column, row)) {
            Some(told) => told.contains(&index),
            // The command that is noted now changed it.
            None => self.is_own(pc.who, index) && tells(row, fact, &self.events[index]),
        })
    }

    /// Whether what the command says about `fact` counts in the project `name`: its column has that
    /// name, or one it was moved to.
    fn is_in(&self, pc: &Pc, index: usize, fact: &str, name: &str, known: &Known) -> bool {
        let named = |column: &str| self.name_of(column, known) == name;
        let event = &self.events[index];
        let moves = known.iter().map(|later| &self.events[*later]);
        let moves = moves.filter(|later| later.fact == fact);
        let mut left = false;
        for later in moves {
            if let Did::Move { of, only } = &later.did {
                if of.contains(&index) && named(&later.column) {
                    return true;
                }
                left |= only.contains(&index);
            }
        }
        // Another copy of the folder may have brought the same command there all the same.
        (!left || self.is_there(pc, index, &event.column, fact)) && named(&event.column)
    }

    /// Whether the command counts on the screen of `who`. The private column goes wherever the
    /// folder goes; what was released counts where it was released.
    fn is_here(&self, pc: &Pc, index: usize, name: &str, known: &Known) -> bool {
        let who = pc.who;
        let event = &self.events[index];
        if !event.private {
            return self.is_in(pc, index, &event.fact, name, known);
        }
        let by = match &event.did {
            Did::End { by } => by.as_ref(),
            _ => None,
        };
        let releases = known.range(index..).copied().filter(|later| {
            let release = &self.events[*later];
            release.did == Did::Release && (release.fact == event.fact || Some(&release.fact) == by)
        });
        let releases = releases.filter(|later| self.is_own(self.events[*later].who, index));
        let releases = releases.collect::<Vec<_>>();
        // An ending stays with a private statement of the same fact, whatever its reason does.
        let itself = known.iter().any(|said| {
            let said = &self.events[*said];
            matches!(said.did, Did::Say { .. }) && said.private && said.fact == event.fact
        });
        let deleted = known.range(index..).any(|later| {
            let erased = &self.events[*later];
            erased.did == Did::ErasePrivate
                && erased.text == event.text
                && self.is_own(who, *later)
                && !matches!(event.did, Did::End { .. })
        });
        let kept = !deleted
            && !releases.iter().any(|later| {
                self.is_own(who, *later) && (!itself || self.events[*later].fact == event.fact)
            });
        (self.is_own(who, index) && kept)
            || self.followed(index, Some(name), known)
            || releases
                .iter()
                .any(|later| self.is_in(pc, *later, &event.fact, name, known))
    }

    /// Whether the folder of a private ending moved it into a column of the project `name`, which it
    /// does once the ended fact and the reason are both public.
    fn followed(&self, index: usize, name: Option<&str>, known: &Known) -> bool {
        let event = &self.events[index];
        event.private
            && matches!(event.did, Did::End { .. })
            && known.iter().any(|later| {
                let moved = &self.events[*later];
                let here = |name| self.name_of(&moved.column, known) == name;
                matches!(&moved.did, Did::Move { of, .. } if of.contains(&index))
                    && moved.fact == event.fact
                    && name.is_none_or(here)
            })
    }

    /// Whether a command of any computer made the fact public.
    fn is_public(&self, fact: &str) -> bool {
        self.events.iter().any(|event| {
            let said = matches!(event.did, Did::Say { .. }) && !event.private;
            event.fact == fact && (said || event.did == Did::Release)
        })
    }

    /// Endings by a fact that this folder released later. They have to reach everybody, so the
    /// judge counts them even where they never arrived.
    fn released(&self, pc: &Pc) -> Known {
        let past = &self.past[&pc.who];
        let own = past.iter().copied();
        let own = own.filter(|index| self.is_own(pc.who, *index));
        let released = own.clone().filter(|index| {
            let event = &self.events[*index];
            let Did::End { by: Some(by) } = &event.did else {
                return false;
            };
            // What is private here, also again, keeps its endings here.
            event.private
                && !pc.columns.is_private(&event.fact)
                && !pc.columns.is_private(by)
                && own.clone().any(|later| {
                    let release = &self.events[later];
                    later > *index && release.did == Did::Release && release.fact == *by
                })
        });
        released.collect()
    }

    fn note(&mut self, pc: &Pc, fact: &Fact, did: Did, private: bool) -> usize {
        let index = self.events.len();
        let past = self.past.entry(pc.who).or_default().clone();
        let here = self.name_of(&pc.columns.own, &past);
        let shown = past
            .iter()
            .copied()
            .filter(|event| self.is_here(pc, *event, &here, &past))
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

    /// Whether the folder gave the command in this column, released it there or moved it there.
    fn given_in(&self, who: usize, past: &Known, index: usize, column: &str) -> bool {
        let event = &self.events[index];
        let by = match &event.did {
            Did::End { by } => by.as_ref(),
            _ => None,
        };
        (!event.private && event.column == column)
            || past.iter().any(|later| {
                let after = &self.events[*later];
                let brings = match &after.did {
                    Did::Move { of, .. } => of.contains(&index),
                    Did::Release => {
                        event.private
                            && *later > index
                            && (after.fact == event.fact || Some(&after.fact) == by)
                    }
                    _ => false,
                };
                brings && after.column == column && self.is_own(who, *later)
            })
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
                    let here = match &event.did {
                        Did::Move { .. } => event.column == *column && event.fact == *fact,
                        _ => tells(row, fact, event),
                    };
                    self.is_own(pc.who, *index)
                        && here
                        && self.given_in(pc.who, past, *index, column)
                });
                let told = told.collect::<Known>();
                // Two copies of a folder can end the same statements for the same reason and so
                // write the same row; it tells of both endings.
                let ends = told.iter().copied();
                let ends = ends.filter(|event| matches!(self.events[*event].did, Did::End { .. }));
                let ends = ends.collect::<Known>();
                let known = self.log.entry(key);
                known.and_modify(|row| row.extend(ends)).or_insert(told);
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

    /// Rows of two copies that came together tell what both told.
    fn write_joined(&mut self, one: &Shared, two: &Shared, joined: &Shared) {
        for (column, rows) in &joined.columns {
            for (fact, row) in rows {
                let key = version(column, row);
                let sides = [one, two].map(|side| side.row(column, fact));
                if self.log.contains_key(&key) || sides.iter().all(Option::is_none) {
                    continue;
                }
                let told = sides.into_iter().flatten();
                let told = told.filter_map(|row| self.log.get(&version(column, row)));
                let told = told.flatten().copied().collect::<Known>();
                self.log.insert(key, told);
            }
        }
    }

    /// A computer that lost its copy knows what it has not sent and what never left it.
    fn forget(&mut self, pc: &Pc) {
        let mut known = self.told_by(&pc.columns.shared);
        let mine = |index: &usize| {
            let event = &self.events[*index];
            let row = pc.columns.private.get(&event.fact);
            let kept = row.is_some_and(|row| tells(row, &event.fact, event));
            self.is_own(pc.who, *index) && event.private && kept
        };
        known.extend(self.past[&pc.who].iter().copied().filter(mine));
        let releases = self.past[&pc.who].iter().copied();
        let releases = releases.filter(|index| {
            matches!(self.events[*index].did, Did::Release | Did::ErasePrivate)
                && self.is_own(pc.who, *index)
        });
        known.extend(releases);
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
        Did::Say { .. } => about && !row.statements.is_empty(),
        Did::End { by } => about && row.ended.contains_key(by.as_deref().unwrap_or(FORGOTTEN)),
        Did::Label { name, .. } => about && row.labels.contains_key(*name),
        Did::Release => {
            (about && !row.statements.is_empty()) || row.ended.contains_key(&event.fact)
        }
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
    /// A backup of the whole folder, with what it knew.
    whole: Option<(Columns, usize, Known)>,
}

fn heading(name: &str) -> Heading {
    Heading {
        schema_version: COLUMN_SCHEMA_VERSION,
        n: 1,
        name: name.to_owned(),
        id: String::new(),
        saw: BTreeSet::new(),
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
        let cloud = self.take(world);
        self.give(world, &cloud, broken)
    }

    /// The first half of a sync. Returns the cloud as it was.
    fn take(&mut self, world: &mut World) -> Shared {
        let here = self.files.iter();
        let here = here.filter(|(id, _)| !self.columns.is_private(id));
        let here = here.map(|(_, fact)| fact.clone()).collect::<Vec<_>>();
        let cloud = world.clouds[self.cloud].clone();
        let unsent = self.columns.unsent.clone();
        let before = self.columns.own.clone();
        let own = |columns: &Columns| columns.shared.columns.get(&columns.own).cloned();
        let lost = self.columns.is_lost();
        let older = self.columns.shared.clone();
        let private = self.columns.private.clone();
        if self.columns.receive(&cloud, &here, &mut || world.tag()) {
            assert_ne!(self.columns.own, before);
            assert!(lost || world.copied.contains(&before), "taken for a copy");
            let name = self.columns.name().to_owned();
            self.note_name(world, &name);
            for (id, row) in own(&self.columns).unwrap_or_default() {
                let past = &world.past[&self.who];
                let of = past.iter().copied().filter(|index| {
                    let event = &world.events[*index];
                    world.is_own(self.who, *index)
                        && tells(&row, &id, event)
                        && world.given_in(self.who, past, *index, &before)
                });
                let of = of.collect::<Known>();
                let there = cloud.row(&before, &id);
                let there = there.map(|row| world.log[&version(&before, row)].clone());
                let there = there.unwrap_or_default();
                let only = of.difference(&there).copied().collect();
                let did = Did::Move { of, only };
                let index = world.note(self, &nothing(), did, false);
                world.events[index].fact.clone_from(&id);
                world.events[index].text.clone_from(&row.text);
                let statement = row.latest().map(|(_, said)| said);
                if statement.is_some_and(|said| said.before) && !unsent.contains(&id) {
                    self.note_before(world, &statement.unwrap().fact);
                }
            }
        }
        self.note_followed(world, &private);
        world.write_joined(&older, &cloud, &self.columns.shared);
        world.write_down(self);
        let told = world.told_by(&self.columns.shared);
        world.past.get_mut(&self.who).unwrap().extend(told);
        self.refresh();
        cloud
    }

    /// Note the endings that left the private column, `private` before, with what was received.
    fn note_followed(&self, world: &mut World, private: &Column) {
        for (fact, row) in private {
            for by in row.ended.keys() {
                let has = |row: Option<&Row>| row.is_some_and(|row| row.ended.contains_key(by));
                let own = self.columns.shared.row(&self.columns.own, fact);
                if has(self.columns.private.get(fact)) || !has(own) {
                    continue;
                }
                for fact in [fact, by] {
                    assert!(world.is_public(fact) && !self.columns.is_private(fact));
                }
                let of = world.past[&self.who].iter().copied().filter(|index| {
                    let event = &world.events[*index];
                    let same = event.did
                        == Did::End {
                            by: Some(by.clone()),
                        };
                    same && event.private && event.fact == *fact && world.is_own(self.who, *index)
                });
                let of = of.collect();
                let only = Known::new();
                let index = world.note(self, &nothing(), Did::Move { of, only }, false);
                world.events[index].fact.clone_from(fact);
                world.events[index].text.clone_from(&row.text);
            }
        }
    }

    /// The second half; the cloud may have changed since `cloud`.
    fn give(&mut self, world: &mut World, cloud: &Shared, broken: Option<&mut Dice>) -> bool {
        let mut send = self.columns.to_send(cloud);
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
        let older = cloud.clone();
        cloud.marks_from(send);
        cloud.merge(send);
        cloud.drop_erased();
        let cloud = cloud.clone();
        world.write_joined(&older, send, &cloud);
    }

    fn note_before(&self, world: &mut World, fact: &Fact) {
        world.note(self, fact, Did::Say { before: true }, false);
    }

    /// Facts that are here without a command.
    fn join(&mut self, world: &mut World, here: &[Fact]) {
        let had = |columns: &Columns, id: &str| {
            let row = columns.shared.row(&columns.own, id);
            Some(row?.latest()?.0.to_owned())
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
            let also = self.columns.earlier.difference(&self.columns.split);
            let also = also.cloned().collect::<BTreeSet<_>>();
            self.columns.rename(name, &also, &mut || world.tag());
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
        known.iter().copied().find(|at| {
            let other = &world.events[*at];
            let same = world.is_own(other.who, index);
            other.did == Did::Release && same && other.fact == fact
        })
    };
    if world.followed(index, None, known) {
        return true;
    }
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
        // What was erased here before the release did not leave with it.
        return !world.events[at].past.range(index..).any(|erased| {
            let other = &world.events[*erased];
            other.did == Did::ErasePrivate
                && other.text == event.text
                && matches!(event.did, Did::Say { .. } | Did::Label { .. })
                && world.is_own(other.who, index)
        });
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

/// The statements that count: until a later one took their place in every row that has them.
fn latest(world: &World, places: &BTreeMap<usize, BTreeSet<&str>>) -> Vec<usize> {
    let is_before = |index: usize| world.events[index].did == (Did::Say { before: true });
    let replaced = |index: usize, place: &str| {
        places.iter().any(|(later, there)| {
            let event = &world.events[*later];
            there.contains(place)
                && world.is_own(event.who, index)
                && event.past.contains(&index)
                && (is_before(index) || !is_before(*later))
        })
    };
    let counts = places
        .iter()
        .filter(|(index, there)| there.iter().any(|place| !replaced(**index, place)));
    counts.map(|(index, _)| *index).collect()
}

fn promise(world: &World, pc: &Pc, known: &Known) -> BTreeMap<String, Promise> {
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
        let own = world.is_own(pc.who, *index);
        let seen = !event.private || own || free(*index);
        let deleted = matches!(event.did, Did::Say { .. } | Did::Label { .. })
            && event.private
            && own
            && !free(*index)
            && known.range(*index..).any(|at| {
                let (at, later) = (*at, &world.events[*at]);
                later.did == Did::ErasePrivate
                    && world.is_own(pc.who, at)
                    && later.text == event.text
            });
        seen && !deleted
            && marks(event).is_subset(&event.past)
            && world.is_here(pc, *index, &here, known)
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
        let places = said
            .iter()
            .map(|index| (*index, world.places(pc, known, *index)))
            .collect::<BTreeMap<_, _>>();
        let latest = latest(world, &places);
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
                // Copies of one folder with one column between them are one author, and a command
                // of any of them tells who it is.
                let (same, other): (Vec<_>, Vec<_>) = said
                    .iter()
                    .filter(|said| !places[said].is_empty())
                    .partition(|said| !places[said].is_disjoint(&places[index]));
                same.into_iter().copied().all(is_before) && !other.is_empty()
            }),
        };
        ((*fact).to_owned(), promise)
    });
    judged.collect()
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

/// Judge one screen now. `due` are commands of others that have to have arrived.
fn look(world: &World, pc: &Pc, due: &Known) -> Vec<String> {
    if !pc.linked || pc.columns.is_lost() {
        return Vec::new();
    }
    let known = world.past[&pc.who].union(due).copied().collect();
    let promise = promise(world, pc, &known);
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
    let due = pcs.iter().flat_map(|pc| world.released(pc)).collect();
    let mut wrong = pcs
        .iter()
        .flat_map(|pc| look(world, pc, &due))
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
    let private = world.events.iter().filter(|event| event.private);
    for event in private.filter(|event| matches!(event.did, Did::Say { .. })) {
        if !world.is_public(&event.fact) && world.left.contains(&event.fact) {
            wrong.push("private knowledge was sent".to_owned());
        }
    }
    for cloud in &world.clouds {
        for text in cloud.marks.keys() {
            let mut same = world.events.iter().filter(|event| event.text == *text);
            if !same.any(|event| world.is_public(&event.fact)) {
                wrong.push("the number of a private text was sent".to_owned());
            }
        }
    }
    let cloud = &world.clouds[pcs[0].cloud];
    for row in cloud.columns.values().flat_map(Column::values) {
        let erased = world.events.iter().enumerate();
        // A mark that only a folder knew which is gone now cannot be kept.
        let kept = cloud.marks.get(&row.text).into_iter().flatten();
        let kept = kept.map(|mark| world.marks[mark]).collect::<Known>();
        let erased = erased.filter(|(index, _)| kept.contains(index));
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

/// A private fact replaces another one, which is erased before the first is released.
fn erase_then_release(world: &mut World, pc: &mut Pc, dice: &mut Dice, count: &mut usize) {
    if !pc.linked || !pc.ready(world, true) {
        return;
    }
    *count += 1;
    let [gone, next] = ["gone", "next"].map(|text| {
        let text = format!("{text}{}{count}", pc.truth);
        super::fact("t0", &text)
    });
    pc.say(world, &gone, true, true);
    pc.say(world, &next, true, true);
    pc.end(world, &gone, Some(&next), true);
    pc.erase(world, &gone);
    // Otherwise it may be released later, or never.
    if dice.percent(70) {
        pc.release(world, &next);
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
            let private = private.filter_map(|row| Some(row.latest()?.1.fact.clone()));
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
        (55, _) if pc.linked && !pc.columns.is_lost() => {
            pc.whole = Some((pc.columns.clone(), pc.who, world.past[&pc.who].clone()));
        }
        (56, _) if pc.linked => {
            // The whole folder comes back from a backup, and work goes on before the next sync.
            if let Some((columns, who, past)) = pc.whole.clone() {
                world.copied.insert(pc.columns.own.clone());
                pc.who = world.copy(who, &columns, &past);
                pc.columns = columns;
                pc.refresh();
            }
        }
        (57, _) if pc.linked && !pc.columns.is_lost() => {
            // The folder is copied to another computer, and both go on.
            let past = world.past[&pc.who].clone();
            let copy = Pc {
                who: world.copy(pc.who, &pc.columns, &past),
                truth: pc.truth,
                cloud: pc.cloud,
                columns: pc.columns.clone(),
                linked: true,
                files: pc.files.clone(),
                private_files: pc.private_files.clone(),
                backup: pc.backup.clone(),
                whole: None,
            };
            let other = dice.below(pcs.len());
            if other != at {
                pcs[other] = copy;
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
        (63..=64, _) if pc.linked => {
            // Two computers send at once: neither has seen what the other sends.
            let other = dice.below(pcs.len());
            let meets = |pc: &Pc| pc.linked && pc.cloud == pcs[at].cloud;
            if other != at && meets(&pcs[other]) {
                let clouds = [at, other].map(|pc| pcs[pc].take(world));
                for (pc, cloud) in [at, other].into_iter().zip(&clouds) {
                    pcs[pc].give(world, cloud, None);
                }
            }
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
    // Dice of their own, so that the other orders stay as they were.
    let mut extra = Dice(!seed);
    let erases = extra.percent(25);
    for now in 0..60 {
        for (pc, joins) in pcs.iter_mut().zip(&joins) {
            if *joins == now && !pc.linked {
                pc.link(&mut world);
            }
        }
        let at = dice.below(pcs.len());
        if erases && extra.percent(10) {
            erase_then_release(&mut world, &mut pcs[at], &mut extra, &mut count);
        }
        step(&mut world, &mut pcs, at, &mut dice, &mut count);
        let wrong = look(&world, &pcs[at], &Known::new());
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
    let one = pcs.iter().all(|pc| pc.truth == pcs[0].truth);
    for pc in pcs.iter_mut().filter(|pc| one || pc.truth == 'Q') {
        pc.rename(&mut world, "new");
        let current = pc.files.values().cloned().collect::<Vec<_>>();
        if let Some(fact) = dice.pick(&current).filter(|_| dice.percent(50)) {
            pc.end(&mut world, &fact, None, true);
        }
        wrong.extend(look(&world, pc, &Known::new()));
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

/// The judge has to see an ending that never left, although nobody who misses it knows of it.
#[test]
fn the_judge_misses_no_ending_that_stayed_behind() {
    let mut world = World {
        clouds: vec![Shared::default(), Shared::default()],
        ..World::default()
    };
    let mut pcs = ["P", "P"].map(|_| Pc::new(&mut world, 'P', 0, "app"));
    let [mac, pc] = &mut pcs;
    let (old, own) = (super::fact("t", "old"), super::fact("t", "own"));
    mac.link(&mut world);
    pc.link(&mut world);
    mac.say(&mut world, &old, false, true);
    mac.sync(&mut world, None);
    pc.sync(&mut world, None);
    pc.say(&mut world, &own, true, true);
    pc.end(&mut world, &old, Some(&own), true);
    pc.columns.lose_copy();
    world.forget(pc);
    pc.cloud = 1;
    pc.sync(&mut world, None);
    pc.release(&mut world, &own);
    pc.sync(&mut world, None);
    mac.cloud = 1;
    settle(&mut world, &mut pcs);
    assert_eq!(judge(&world, &pcs), Vec::<String>::new());
}

/// `HIVE_COLUMN_ORDERS=first..last` runs others, for a longer search.
#[test]
fn random_orders_keep_the_promise() {
    let orders = std::env::var("HIVE_COLUMN_ORDERS").ok();
    let orders = orders.as_deref().and_then(|orders| orders.split_once(".."));
    let (first, last) = orders.map_or((0, 400), |(first, last)| {
        (first.parse().unwrap(), last.parse().unwrap())
    });
    // Two copies of a folder once wrote the same row here.
    let again = orders.is_none().then_some(813_487);
    let wrong = (first..last)
        .chain(again)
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
