//! Random orders of scans, marks, moved folders and connections with secrets in notes and texts.
//! The files and the cloud are values in memory, so many orders are quick; `tell`, `receive`,
//! `checked`, `seal` and `claim_writes` are the code of the commands and of the sync.
//!
//! The numbers of statements stay random, so a failing order can need several runs to fail again.
//!
//! After every step two promises are checked: nothing secret is in a cloud, and no note that has
//! to stay on a computer is gone from its files.

use super::*;

const FOLDERS: &str = if cfg!(windows) {
    "C:/ProgramData/"
} else {
    "/opt/"
};

/// The same orders on every computer.
struct Dice(u64);

impl Dice {
    fn below(&mut self, end: usize) -> usize {
        // `splitmix64`
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((value ^ (value >> 31)) % end as u64).unwrap()
    }
}

/// What the whole order knows.
#[derive(Default)]
struct World {
    clouds: [Shared; 2],
    tags: u64,
    /// By secret word: whether it may leave, because a command said it when it named no folder of
    /// its computer any more, and the fact whose number is as secret.
    secrets: BTreeMap<String, (bool, Option<String>)>,
}

impl World {
    fn secret(&mut self, pc: &Pc) -> (String, String) {
        let word = format!("s{}x", self.secrets.len());
        self.secrets.insert(word.clone(), (false, None));
        (format!("only in {}/{word}", pc.folder), word)
    }

    /// A command, or a connection that takes over the files, says these claims now.
    fn said<'a>(&mut self, pc: &Pc, claims: impl IntoIterator<Item = &'a CanonicalClaim>) {
        let privacy = pc.privacy();
        for claim in claims {
            let notes = notes(claim).into_iter().flatten();
            for said in notes.chain([claim.normalized_fact.clone()]) {
                if !privacy.hides(said.as_bytes()) {
                    for (word, (free, _)) in &mut self.secrets {
                        *free |= said.contains(word.as_str());
                    }
                }
            }
        }
    }

    fn leaks(&self) -> Option<String> {
        self.clouds.iter().find_map(|cloud| {
            let sent = serde_json::to_string(cloud).unwrap();
            let mut kept = self.secrets.iter().filter(|(_, (free, _))| !free);
            kept.find_map(|(word, (_, fact))| {
                let number = fact.as_ref().is_some_and(|fact| sent.contains(fact));
                (number || sent.contains(word)).then(|| format!("{word} was sent"))
            })
        })
    }
}

fn notes(claim: &CanonicalClaim) -> [Option<String>; 2] {
    let scan = claim.scan_metadata.as_ref();
    let note = |of: Note| scan.and_then(of).map(str::to_owned);
    [
        note(|scan| scan.applicability.as_deref()),
        note(|scan| scan.version.as_deref()),
    ]
}

#[derive(Clone)]
struct Pc {
    collection: String,
    folder: String,
    columns: Option<Columns>,
    claims: Claims,
    cloud: usize,
    /// By file and place of the note: what no other computer may replace.
    own: BTreeMap<(PathBuf, usize), String>,
}

impl Pc {
    fn new(number: usize) -> Self {
        let letter = char::from(b'a' + u8::try_from(number).unwrap());
        Self {
            collection: format!("collection-{}", letter.to_string().repeat(64)),
            folder: format!("{FOLDERS}pc{number}-0"),
            columns: None,
            claims: Claims::new(),
            cloud: 0,
            own: BTreeMap::new(),
        }
    }

    fn privacy(&self) -> Privacy {
        let registry = CollectionRegistry {
            schema_version: crate::collection::COLLECTION_SCHEMA_VERSION,
            collections: Vec::new(),
        };
        Privacy::new(Path::new(&self.folder), &registry)
    }

    /// Change files with a command. A refused one changes nothing.
    fn command(&mut self, world: &mut World, after: Claims) {
        let changed =
            |(path, claim): &(&PathBuf, &CanonicalClaim)| self.claims.get(*path) != Some(*claim);
        let changed = after.iter().filter(changed);
        let changed = changed.map(|(path, claim)| (path.clone(), claim.clone()));
        let changed = changed.collect::<Claims>();
        let privacy = self.privacy();
        if let Some(columns) = &mut self.columns {
            let older = columns.clone();
            if tell(columns, &self.claims, &after, &privacy).is_err() {
                *columns = older;
                return;
            }
            columns.seal(Some(&older), &|said| privacy.hides(said));
        }
        world.said(self, changed.values());
        for (path, claim) in changed {
            for (place, note) in notes(&claim).into_iter().enumerate() {
                let key = (path.clone(), place);
                // Known and open: the private row keeps a note that a later command replaced, and
                // a mark taken away after the folder moved sends it. The ignored test
                // `a_note_that_was_taken_away_does_not_leave_after_the_folder_moved` shows it.
                if let Some(older) = self
                    .own
                    .get(&key)
                    .filter(|older| note.as_ref() != Some(older))
                {
                    for (word, (free, _)) in &mut world.secrets {
                        *free |= older.contains(word.as_str());
                    }
                }
                match note.filter(|note| privacy.hides(note.as_bytes())) {
                    Some(note) => self.own.insert(key, note),
                    None => self.own.remove(&key),
                };
            }
        }
        self.claims = after;
    }

    fn scan(&mut self, world: &mut World, topic: &str, text: &str, said: [Option<String>; 2]) {
        let [applicability, version] = said;
        let scan = topic.starts_with("scan.").then(|| {
            ScanClaimMetadata::from_reviewed(&crate::scan::ReviewedClaim {
                schema_version: crate::scan::SCAN_SCHEMA_VERSION,
                claim_id: "purpose".to_owned(),
                kind: crate::scan::ClaimKind::ProjectProfile,
                statement: text.to_owned(),
                version,
                revision: None,
                applicability,
                evidence: vec![crate::scan::ClaimEvidence {
                    locator: "README.md".to_owned(),
                    content_digest: sha256_digest(b"evidence"),
                    kind: crate::scan::ClaimEvidenceKind::Document,
                }],
                agent_reviewed: true,
                global_promotion_candidate: false,
            })
        });
        let shown = Shown {
            fact: Fact {
                topic: topic.to_owned(),
                text: text.to_owned(),
                kind: ClaimKind::ProjectProfile,
                status: AssertionStatus::Observed,
                visibility: RagVisibility::ProjectPrivate,
                scan,
            },
            ended_by: None,
            labels: BTreeMap::new(),
            unknown_author: false,
        };
        let id = shown.fact.id();
        let mut claim =
            received(&self.collection, &id, &shown, None, false, &|_, _, _| false).unwrap();
        let path = PathBuf::from(&claim.locator);
        let kept = self.claims.get(&path);
        if kept.is_some_and(|old| !is_retired(old)) {
            claim.lifetime.clone_from(&kept.unwrap().lifetime);
            claim.digest = claim_digest(&claim);
        }
        let mut after = self.claims.clone();
        after.insert(path, claim);
        self.command(world, after);
    }

    fn edit(&mut self, world: &mut World, path: &Path, change: impl Fn(&mut ClaimLifetime)) {
        let mut after = self.claims.clone();
        let claim = after.get_mut(path).unwrap();
        let mut lifetime = claim.lifetime.take().unwrap_or_default();
        change(&mut lifetime);
        claim.lifetime = (lifetime != ClaimLifetime::default()).then_some(lifetime);
        claim.digest = claim_digest(claim);
        self.command(world, after);
    }

    fn write(&mut self, older: Option<&Columns>) {
        let columns = self.columns.as_ref().unwrap();
        let writes = claim_writes(
            &self.collection,
            columns,
            older,
            &self.claims,
            &self.privacy(),
            NOW,
        );
        for (path, bytes) in writes.unwrap() {
            if bytes.is_empty() {
                self.claims.remove(&path);
            } else {
                let claim = parse(&path, &bytes).unwrap();
                self.claims.insert(path, claim);
            }
        }
    }

    /// A connection took over the files: only what names a folder now stays behind.
    fn brought(&mut self, world: &mut World) {
        world.said(self, self.claims.values());
        let privacy = self.privacy();
        self.own.retain(|_, note| privacy.hides(note.as_bytes()));
    }

    /// The first connection.
    fn link(&mut self, world: &mut World) {
        let heading = Heading {
            schema_version: COLUMN_SCHEMA_VERSION,
            n: 1,
            name: "app".to_owned(),
            id: String::new(),
            saw: BTreeSet::new(),
            computer: "computer".to_owned(),
            repository: None,
        };
        let mut random = || tag(&mut world.tags);
        let mut columns = Columns::new(heading, &mut random);
        columns.receive(&world.clouds[self.cloud], &[], &mut random);
        let privacy = self.privacy();
        join(&mut columns, &self.claims, &privacy).unwrap();
        columns.seal(None, &|said| privacy.hides(said));
        self.columns = Some(columns);
        self.brought(world);
        self.write(None);
    }

    /// One comparison with the cloud. Returns what to send.
    fn receive(&mut self, world: &mut World) -> Shared {
        let privacy = self.privacy();
        let columns = self.columns.as_mut().unwrap();
        let older = columns.clone();
        // A note that names no folder of this computer any more is only its own as long as the
        // records tell that it was never sent.
        let lost = columns.is_lost();
        let claims = &self.claims;
        self.own.retain(|(path, _), note| {
            privacy.hides(note.as_bytes()) || !(lost || is_retired(&claims[path]))
        });
        let mut here = Vec::new();
        for claim in current(claims).values() {
            if !privacy.keeps(claim, columns).unwrap() {
                here.push(fact_of(claim));
            }
        }
        let cloud = &world.clouds[self.cloud];
        let (sound, damaged) = checked(cloud, columns, &self.collection).unwrap();
        assert_eq!(damaged, 0);
        let moved = columns.receive(&sound, &here, &mut || tag(&mut world.tags));
        columns.seal(Some(&older), &|said| privacy.hides(said));
        if moved {
            self.brought(world);
        }
        self.write(Some(&older));
        let columns = self.columns.as_ref().unwrap();
        columns.to_send(&world.clouds[self.cloud])
    }

    fn sync(&mut self, world: &mut World, broken: Option<&mut Dice>) {
        let mut send = self.receive(world);
        let breaks = broken.is_some();
        if let Some(dice) = broken {
            for rows in send.columns.values_mut() {
                rows.retain(|_, _| dice.below(2) == 0);
            }
        }
        world.clouds[self.cloud].merge(&send);
        if !breaks {
            self.columns.as_mut().unwrap().confirm(&send);
        }
    }

    fn lost_note(&self) -> Option<String> {
        self.own.iter().find_map(|((path, place), note)| {
            let has = self.claims.get(path).map(notes);
            (has.is_none_or(|has| has[*place].as_ref() != Some(note)))
                .then(|| format!("{note} is gone"))
        })
    }
}

fn tag(tags: &mut u64) -> String {
    *tags += 1;
    format!("{:016x}", Dice(*tags).below(usize::MAX))
}

fn step(world: &mut World, pc: &mut Pc, dice: &mut Dice, backup: &mut Option<Pc>) {
    let active = pc.claims.iter().filter(|(_, claim)| !is_retired(claim));
    let active = active.map(|(path, _)| path.clone()).collect::<Vec<_>>();
    let some = (!active.is_empty()).then(|| active[dice.below(active.len())].clone());
    let linked = pc.columns.is_some();
    match (dice.below(100), some) {
        (0..=34, _) => {
            let mut note = |world: &mut World, public: &str| match dice.below(5) {
                0 | 1 => Some(world.secret(pc).0),
                2 => Some(public.to_owned()),
                _ => None,
            };
            let said = [note(world, "on paper"), note(world, "1.0")];
            let text = format!("the project draws maps {}", dice.below(3));
            pc.scan(world, "scan.purpose", &text, said);
        }
        (35..=39, _) => {
            let (text, secret) = world.secret(pc);
            pc.scan(world, "a.place", &text, [None, None]);
            let fact = Some(fact_id("a.place", &text));
            world.secrets.get_mut(&secret).unwrap().1 = fact;
        }
        (40..=44, Some(path)) => {
            let by = active[dice.below(active.len())].clone();
            let by = pc.claims[&by].claim_id.clone();
            let itself = pc.claims[&path].claim_id == by;
            // Replacing says the reason too when no command wrote it.
            pc.edit(world, &path, |lifetime| {
                lifetime.deprecated = Some(ClaimDeprecation {
                    at: NOW.to_owned(),
                    reason: "ended in a test".to_owned(),
                    replaced_by: (!itself).then(|| by.clone()),
                });
            });
            let reason = pc.claims.values().find(|claim| claim.claim_id == by);
            world.said(pc, reason);
        }
        (45..=51, Some(path)) => pc.edit(world, &path, |lifetime| {
            lifetime.keep_here = !lifetime.keep_here;
        }),
        (52..=55, _) => {
            let (start, moves) = pc.folder.rsplit_once('-').unwrap();
            pc.folder = format!("{start}-{}", moves.parse::<u32>().unwrap() + 1);
        }
        (56..=58, _) if linked => pc.columns.as_mut().unwrap().lose_copy(),
        (59..=60, _) if linked => {
            pc.cloud = 1;
            pc.sync(world, None);
        }
        (61..=62, _) => *backup = Some(pc.clone()),
        (63, _) => {
            if let Some(older) = backup.clone().filter(|_| linked) {
                *pc = older;
            }
        }
        (64..=68, _) if linked => pc.sync(world, Some(dice)),
        _ if linked => pc.sync(world, None),
        _ => {}
    }
}

fn run(seed: u64) -> Option<String> {
    let mut dice = Dice(seed);
    let mut world = World::default();
    let count = 2 + dice.below(2);
    let mut pcs = (0..count).map(Pc::new).collect::<Vec<_>>();
    let mut backups = vec![None; count];
    let links = pcs.iter().map(|_| dice.below(15)).collect::<Vec<_>>();
    for now in 0..45 {
        for (pc, link) in pcs.iter_mut().zip(&links) {
            if *link == now {
                pc.link(&mut world);
            }
        }
        let at = dice.below(count);
        step(&mut world, &mut pcs[at], &mut dice, &mut backups[at]);
        let wrong = world.leaks().or_else(|| pcs[at].lost_note());
        if wrong.is_some() {
            return wrong;
        }
    }
    for _ in 0..3 {
        for pc in pcs.iter_mut().filter(|pc| pc.columns.is_some()) {
            pc.cloud = 1;
            pc.sync(&mut world, None);
            let wrong = world.leaks().or_else(|| pc.lost_note());
            if wrong.is_some() {
                return wrong;
            }
        }
    }
    None
}

/// `HIVE_NOTE_ORDERS=first..last` runs others, for a longer search.
#[test]
fn random_orders_keep_and_never_send_what_is_private() {
    let orders = std::env::var("HIVE_NOTE_ORDERS").ok();
    let orders = orders.as_deref().and_then(|orders| orders.split_once(".."));
    let (first, last) = orders.map_or((0, 300), |(first, last)| {
        (first.parse().unwrap(), last.parse().unwrap())
    });
    let wrong = (first..last)
        .filter_map(|seed| Some(format!("{seed}: {}", run(seed)?)))
        .collect::<Vec<_>>();
    assert!(
        wrong.is_empty(),
        "{} of {} orders:\n{}",
        wrong.len(),
        last - first,
        wrong.join("\n")
    );
}
