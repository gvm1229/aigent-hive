//! OV170-428: two or three computers do ordinary things in any order with made-up clouds, and
//! four promises hold: no fact shows up in a project without proof or an answer, no fact is
//! lost, every sync ends well or with one question, and all computers end up equal.
//!
//! `HIVE_RANDOM_SEEDS=100` tries that many orders per test, `HIVE_RANDOM_FIRST=7` starts at one.

use super::super::super::project_identity::evidence;
use super::super::{choices, Computer, END};
use super::change::same_path;
use super::{age, copy, git, repository};
use crate::knowledge::KnowledgeResult;
use hive_wiki::collection::CollectionRecord;
use hive_wiki::project_link::ProjectLinks;
use hive_wiki::shared::canonical_root;
use hive_wiki::store::RagStore;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const ADDRESSES: [&str; 3] = [
    "https://github.com/org/starter.git",
    "https://github.com/me/blog.git",
    "git@github.com:me/shop.git",
];
const NAMES: [&str; 3] = ["app", "site", "tool"];

/// Small and repeatable; quality does not matter here.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % sides as u64).unwrap()
    }
}

struct Folder {
    computer: usize,
    path: PathBuf,
    /// Facts recorded here, with the step.
    facts: Vec<(String, usize)>,
    /// Addresses with their history that its own computer told each cloud last.
    synced: [BTreeSet<String>; 2],
    /// The same for the latest sync with any cloud.
    told: BTreeSet<String>,
    /// The user once said no about it, so no address proves anything for it.
    careful: bool,
    /// Hive still knows it.
    listed: bool,
    /// What Hive called it first, which follows from its path.
    first: CollectionRecord,
}

/// How far a sync gets.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Reach {
    End,
    /// The internet ends at one of the calls that send.
    Cut,
    /// Hive ends after the files were written, before it noted anything about them. An older Hive
    /// that syncs once in the same user folder leaves the same.
    Files,
}

/// These became different projects: a user said so, or nothing proves the opposite any more.
struct Cut {
    said: bool,
    /// The cloud where that happened. It says nothing about another one.
    cloud: usize,
    step: usize,
    one: usize,
    others: Vec<usize>,
}

struct World {
    computers: Vec<Computer>,
    /// The cloud each computer uses, and a computer of the account of each cloud.
    clouds: Vec<usize>,
    accounts: [Computer; 2],
    folders: Vec<Folder>,
    /// Folders that may know each other's facts.
    linked: Vec<BTreeSet<usize>>,
    cuts: Vec<Cut>,
    /// Folders that a cloud was given proof or an answer for, by cloud.
    proven: BTreeSet<(usize, usize, usize)>,
    /// Folders whose project had a name in a cloud, by cloud and name. An answer about the name
    /// means their project, also after it went on under another name.
    named: BTreeSet<(usize, String, usize)>,
    /// Backups by computer, with the step and the careful folders of that time.
    saved: BTreeMap<usize, (tempfile::TempDir, usize, Vec<usize>)>,
    step: usize,
    log: String,
    dice: Dice,
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

impl World {
    fn new(seed: u64, count: usize) -> Self {
        // Identifiers follow from paths, so equal paths repeat a run exactly.
        let place = |number: usize| {
            let name = format!("hive-order-{seed}-{number}");
            let fixed = tempfile::Builder::new()
                .prefix(&name)
                .rand_bytes(0)
                .tempdir();
            Computer::empty_in(fixed.unwrap_or_else(|_| tempfile::tempdir().unwrap()))
        };
        let mut one = place(0);
        one.remember("editor", "The user prefers a dark editor");
        one.connect("neon");
        let mut computers = vec![one];
        for number in 1..count {
            let mut next = place(number).sign_in_like(&computers[0]);
            assert_eq!(next.join("neon").code, "hive.cloud-connected");
            computers.push(next);
        }
        let mut other = Computer::new();
        // Another account, so another project of the service.
        other.world.renewed = Some("project-2");
        other.connect("neon");
        Self {
            clouds: vec![0; computers.len()],
            accounts: [Computer::empty().sign_in_like(&computers[0]), other],
            computers,
            folders: Vec::new(),
            linked: Vec::new(),
            cuts: Vec::new(),
            proven: BTreeSet::new(),
            named: BTreeSet::new(),
            saved: BTreeMap::new(),
            step: 0,
            log: String::new(),
            dice: Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
        }
    }

    fn say(&mut self, text: &str) {
        let _ = writeln!(self.log, "{:3} {text}", self.step);
    }

    fn keys(&self, folder: usize) -> BTreeSet<String> {
        evidence(&self.folders[folder].path).map_or_else(BTreeSet::new, |found| found.keys)
    }

    fn link(&mut self, one: usize, other: usize) {
        if self.linked[one].contains(&other) {
            return;
        }
        let all: BTreeSet<_> = self.linked[one]
            .union(&self.linked[other])
            .copied()
            .collect();
        for folder in &all {
            self.linked[*folder].clone_from(&all);
        }
    }

    /// Whether proof or answers in this cloud connect two folders, also over others.
    fn connected(&self, cloud: usize, one: usize, other: usize) -> bool {
        let mut found = BTreeSet::from([one]);
        loop {
            let near = self.proven.iter().filter(|(place, left, right)| {
                *place == cloud && found.contains(left) != found.contains(right)
            });
            let near = near.flat_map(|(_, left, right)| [*left, *right]);
            let near = near.collect::<Vec<_>>();
            if near.is_empty() {
                return found.contains(&other);
            }
            found.extend(near);
        }
    }

    fn pick(&mut self) -> Option<usize> {
        let listed: Vec<_> = (0..self.folders.len())
            .filter(|at| self.folders[*at].listed)
            .collect();
        (!listed.is_empty()).then(|| listed[self.dice.roll(listed.len())])
    }

    fn add(&mut self, computer: usize, path: PathBuf) -> usize {
        self.computers[computer].set_up(&path);
        let first = self.computers[computer].collection(&path).unwrap();
        self.folders.push(Folder {
            first,
            computer,
            path,
            facts: Vec::new(),
            synced: <[BTreeSet<String>; 2]>::default(),
            told: BTreeSet::new(),
            careful: false,
            listed: true,
        });
        self.linked.push(BTreeSet::from([self.folders.len() - 1]));
        self.folders.len() - 1
    }

    /// A new folder: a repository, a clone of one, or no repository at all.
    fn new_folder(&mut self) {
        let computer = self.dice.roll(self.computers.len());
        let name = NAMES[self.dice.roll(NAMES.len())];
        let place = format!("p{}/{name}", self.folders.len());
        let address = ADDRESSES[self.dice.roll(ADDRESSES.len())];
        let path = self.computers[computer].place(&place);
        let kind = self.dice.roll(8);
        let source = (0..self.folders.len())
            .rev()
            .find(|at| self.folders[*at].path.join(".git").exists());
        let text = match (kind, source) {
            (0, _) => "without Git".to_owned(),
            (1..=6, Some(source)) => {
                fs::remove_dir(&path).unwrap();
                let from = self.folders[source].path.clone();
                // Mostly the address the source has now.
                let same = self.dice.roll(3) > 0;
                let own = std::process::Command::new("git")
                    .arg("-C")
                    .arg(&from)
                    .args(["remote", "get-url", "origin"])
                    .output()
                    .unwrap();
                let own = String::from_utf8(own.stdout).unwrap().trim().to_owned();
                let remote = if same { own.as_str() } else { address };
                copy(
                    &from,
                    &path,
                    Some(remote).filter(|remote| !remote.is_empty()),
                );
                format!("clone of {source} at `{remote}`")
            }
            _ => {
                repository(&path, &format!("history {kind}"), Some(address));
                format!("repository at {address}")
            }
        };
        let path = canonical_root(&path).unwrap();
        let folder = self.add(computer, path);
        self.say(&format!("folder {folder} on {computer} ({name}): {text}"));
        if self.dice.roll(4) == 0 {
            self.take_same_path(folder);
        }
        self.note(folder);
    }

    /// The folder has the path of a folder on another computer, so Hive gives both one name.
    fn take_same_path(&mut self, folder: usize) {
        let computer = self.folders[folder].computer;
        let known: BTreeSet<_> = self.computers[computer]
            .registry()
            .into_iter()
            .map(|record| record.collection_id)
            .collect();
        let others: Vec<_> = (0..self.folders.len())
            .filter(|at| self.folders[*at].computer != computer)
            // Hive takes another name when it already knows this one.
            .filter(|at| !known.contains(&self.folders[*at].first.collection_id))
            .collect();
        if others.is_empty() {
            return;
        }
        let other = others[self.dice.roll(others.len())];
        let first = self.folders[other].first.clone();
        same_path(
            &self.computers[computer],
            &self.folders[folder].path,
            &first,
        );
        self.folders[folder].first = first;
        self.say(&format!("folder {folder} has the same path as {other}"));
    }

    fn note(&mut self, folder: usize) {
        let fact = format!("Word{}x{folder}x", self.step);
        let one = &self.folders[folder];
        let key = format!("k.s{}f{folder}", self.step);
        self.computers[one.computer].note(&one.path, &key, &format!("{fact} is known"));
        self.folders[folder].facts.push((fact.clone(), self.step));
        self.say(&format!("folder {folder} learns {fact}"));
    }

    fn change_repository(&mut self, folder: usize) {
        let path = self.folders[folder].path.clone();
        if !path.join(".git").exists() {
            repository(&path, "late history", Some(ADDRESSES[0]));
            self.say(&format!("folder {folder} becomes a repository"));
            return;
        }
        match self.dice.roll(6) {
            0 => {
                git(&path, &["commit", "--quiet", "--amend", "-m", "rewritten"]);
                self.say(&format!("folder {folder} gets another history"));
            }
            1 => {
                let _ = crate::user_install::git_command()
                    .arg("-C")
                    .arg(&path)
                    .args(["remote", "remove", "origin"])
                    .output();
                self.say(&format!("folder {folder} loses its address"));
            }
            _ => {
                let address = ADDRESSES[self.dice.roll(ADDRESSES.len())];
                git(&path, &["config", "remote.origin.url", address]);
                self.say(&format!("folder {folder} is at {address}"));
            }
        }
    }

    fn sync(&mut self, computer: usize) -> usize {
        self.sync_until(computer, Reach::End)
    }

    fn sync_until(&mut self, computer: usize, reach: Reach) -> usize {
        let cloud = self.clouds[computer];
        let here: Vec<_> = (0..self.folders.len())
            .filter(|at| self.folders[*at].computer == computer && self.folders[*at].listed)
            .collect();
        for folder in here {
            let keys = self.keys(folder);
            let said = if self.folders[folder].careful {
                BTreeSet::new()
            } else {
                keys.clone()
            };
            for other in 0..self.folders.len() {
                if other != folder
                    && !self.folders[other].synced[cloud].is_disjoint(&said)
                    && self.lets_in(cloud, other)
                {
                    self.link(folder, other);
                    self.proven.insert((cloud, folder, other));
                }
            }
            self.note_change(folder, cloud, &keys);
            let one = &mut self.folders[folder];
            one.told.clone_from(&keys);
            if reach == Reach::End {
                one.synced[cloud] = said;
            } else {
                // Perhaps the cloud did not hear it.
                one.synced[cloud].extend(said);
            }
        }
        self.pause_cuts(computer);
        if reach != Reach::End {
            return self.end_early(computer, reach);
        }
        let before = self.names_on(computer);
        let mut result = self.computers[computer].run("sync");
        for _ in 0..3 {
            match result.code {
                "hive.cloud-mass-delete-question" => {
                    result = self.computers[computer].choose(&result, 1);
                }
                "hive.cloud-local-only-question" => {
                    result = self.computers[computer].run("sync --local-only upload");
                }
                _ => break,
            }
        }
        let sent = result
            .data
            .as_ref()
            .map_or(0, |data| data["sent"].as_u64().unwrap_or(0));
        self.say(&format!(
            "computer {computer} syncs: {} sent {sent}",
            result.code
        ));
        assert_eq!(result.exit_code, 0, "{}\n{}", result.message, self.log);
        self.note_names(computer, &before);
        self.check();
        usize::try_from(sent).unwrap()
    }

    /// The members that each project record of a cloud names.
    fn records(&self, cloud: usize) -> BTreeMap<String, ProjectLinks> {
        let mut users = self.computers.iter().zip(&self.clouds);
        let Some((user, _)) = users.find(|(_, uses)| **uses == cloud) else {
            return BTreeMap::new();
        };
        let database = user
            .world
            .database(crate::knowledge::cloud::cost::CloudProvider::Neon);
        let database = database.borrow();
        let records = database.items.values().filter_map(|item| {
            let record: serde_json::Value = serde_json::from_str(&item.content).ok()?;
            let aliases: Vec<String> =
                serde_json::from_value(record.get("aliases")?.clone()).ok()?;
            Some((
                item.collection_id.clone(),
                ProjectLinks::from_aliases(&aliases),
            ))
        });
        records.collect()
    }

    fn member(&self, folder: usize) -> String {
        let computer = &self.computers[self.folders[folder].computer];
        computer.records().projects().member
    }

    /// Whether an address is enough to join a project of this folder: in the cloud, every folder of
    /// at least one of them says its address.
    fn lets_in(&self, cloud: usize, folder: usize) -> bool {
        let member = self.member(folder);
        let records = self.records(cloud);
        let known = records.values().filter(|links| {
            let own = links.members.get(&member);
            own.is_some_and(|own| !own.keys.is_disjoint(&self.folders[folder].synced[cloud]))
        });
        let found = known
            .map(|links| links.members.values().all(|one| !one.keys.is_empty()))
            .collect::<Vec<_>>();
        found.is_empty() || found.contains(&true)
    }

    fn names_on(&self, computer: usize) -> Vec<(usize, String)> {
        let here = (0..self.folders.len()).filter(|at| self.folders[*at].computer == computer);
        here.filter_map(|at| Some((at, self.collection(at)?)))
            .collect()
    }

    /// The cloud names this computer in the project of a folder, or the folder just went on from
    /// one name to another one.
    fn note_names(&mut self, computer: usize, before: &[(usize, String)]) {
        let cloud = self.clouds[computer];
        let one = &self.computers[computer];
        let member = one.records().projects().member;
        let database = one
            .world
            .database(crate::knowledge::cloud::cost::CloudProvider::Neon);
        let after = self.names_on(computer);
        let mut named = Vec::new();
        for (folder, name) in &after {
            let path = format!(".hive/portable/collections/{name}/collection.json");
            let database = database.borrow();
            let text = database.items.get(&path).map(|item| item.content.as_str());
            if text.is_some_and(|text| text.contains(&format!("zz-hive-at-{member}"))) {
                named.push((cloud, name.clone(), *folder));
            }
        }
        for (folder, old) in before {
            if after.iter().any(|(at, name)| at == folder && name != old) {
                named.push((cloud, old.clone(), *folder));
            }
        }
        self.named.extend(named);
    }

    /// Another cloud knows nothing of a cut. What is proven there can be shared as long as the
    /// computer uses it.
    fn pause_cuts(&mut self, computer: usize) {
        let cloud = self.clouds[computer];
        let paused: Vec<_> = (0..self.cuts.len())
            .filter(|at| {
                let cut = &self.cuts[*at];
                let mut folders = cut.others.iter().chain([&cut.one]);
                cut.cloud != cloud
                    && folders.any(|at| self.folders[*at].computer == computer)
                    && cut
                        .others
                        .iter()
                        .any(|other| self.connected(cloud, cut.one, *other))
            })
            .collect();
        for at in paused {
            self.cuts[at].step = self.step;
        }
    }

    fn end_early(&mut self, computer: usize, reach: Reach) -> usize {
        let folder = self.computers[computer]
            .root
            .path()
            .join(".hive/runtime/cloud");
        let notes = ["state.json", "projects.json"].map(|name| folder.join(name));
        let before = notes.clone().map(|file| fs::read(file).ok());
        let calls = if reach == Reach::Cut {
            self.dice.roll(3)
        } else {
            0
        };
        let arrives = reach == Reach::Cut && self.dice.roll(2) == 0;
        END.set(Some((calls, arrives)));
        let result = self.computers[computer].run("sync");
        END.set(None);
        if reach == Reach::Files {
            for (file, bytes) in notes.iter().zip(before) {
                match bytes {
                    Some(bytes) => fs::write(file, bytes).unwrap(),
                    None => drop(fs::remove_file(file)),
                }
            }
        }
        let how = if reach == Reach::Files {
            "after the files".to_owned()
        } else {
            format!("at call {calls}, arrived: {arrives}")
        };
        self.say(&format!(
            "computer {computer} syncs and ends {how}: {}",
            result.code
        ));
        self.check();
        0
    }

    /// The computer comes from an older Hive: nothing here tells about connections or origins.
    fn grow_old(&mut self, computer: usize) {
        self.sync(computer);
        age(&self.computers[computer]);
        // An older Hive cannot note such a decision.
        for folder in &mut self.folders {
            folder.careful &= folder.computer != computer;
        }
        self.say(&format!("computer {computer} comes from an older Hive"));
        // An update starts a sync. Until then an older Hive never connected a folder.
        self.sync(computer);
    }

    /// A folder with another address shares nothing new until the address or an answer proves it.
    fn note_change(&mut self, folder: usize, cloud: usize, keys: &BTreeSet<String>) {
        let careful = self.folders[folder].careful;
        let proven = |other: &Folder| !careful && !other.synced[cloud].is_disjoint(keys);
        for other in 0..self.folders.len() {
            if other != folder && proven(&self.folders[other]) {
                self.cuts.retain(|cut| {
                    cut.said || cut.cloud != cloud || (cut.one != folder && cut.one != other)
                });
            }
        }
        let before = &self.folders[folder].told;
        let Some(collection) = self.collection(folder) else {
            return;
        };
        if before.is_empty() || !before.is_disjoint(keys) {
            return;
        }
        // What connected it before counts nowhere any more.
        let here = |other: &Folder| proven(other).then_some(cloud);
        let kept = |(place, one, other): &(usize, usize, usize)| {
            (*one != folder && *other != folder)
                || here(&self.folders[one + other - folder]) == Some(*place)
        };
        let kept = self.proven.iter().filter(|edge| kept(edge)).copied();
        self.proven = kept.collect();
        let mut others = self.members(&collection);
        // An answer that no cloud heard yet connects nobody.
        let heard = |other: usize| {
            let mut clouds = [0, 1].into_iter();
            clouds.any(|place| self.named.contains(&(place, collection.clone(), other)))
        };
        others.retain(|other| *other != folder && heard(*other));
        if !others.is_empty() && !others.iter().any(|other| proven(&self.folders[*other])) {
            self.cuts.push(Cut {
                said: false,
                cloud,
                step: self.step,
                one: folder,
                others,
            });
        }
    }

    /// The folders whose project has this collection now.
    fn members(&self, collection: &str) -> Vec<usize> {
        (0..self.folders.len())
            .filter(|at| self.collection(*at).as_deref() == Some(collection))
            .collect()
    }

    fn collection(&self, folder: usize) -> Option<String> {
        let folder = &self.folders[folder];
        let computer = &self.computers[folder.computer];
        let found = folder.listed.then(|| computer.collection(&folder.path))??;
        Some(found.collection_id)
    }

    /// Answer the open question of a computer, if there is one.
    fn answer(&mut self, computer: usize, same: bool) -> bool {
        let screen = self.computers[computer].run("conflicts");
        if screen.code == "hive.cloud-no-conflicts" {
            return false;
        }
        assert_eq!(screen.code, "hive.cloud-conflict-question", "{}", self.log);
        if !screen
            .message
            .contains("the same one you use on another computer")
        {
            let keep = choices(&screen).iter().position(|choice| {
                choice
                    .as_ref()
                    .is_some_and(|text| text.contains("--answer this-computer"))
            });
            let keep = keep.unwrap_or(0);
            self.computers[computer].choose(&screen, keep);
            self.say(&format!(
                "computer {computer} keeps its own: {}",
                screen.message
            ));
            return true;
        }
        let (own, other) = self.computers[computer].open_question();
        let (mine, others) = (self.members(&own), self.members(&other));
        let done: KnowledgeResult = self.computers[computer].choose(&screen, usize::from(!same));
        assert_eq!(
            done.code, "hive.cloud-conflict-settled",
            "{}\n{}",
            done.message, self.log
        );
        let all = mine.clone();
        let mine = mine
            .into_iter()
            .find(|at| self.folders[*at].computer == computer)
            .unwrap();
        self.say(&format!(
            "computer {computer}: folder {mine} and {others:?} are the same: {same}"
        ));
        // A copy that no folder of another computer belongs to is no other project.
        let member = self.member(mine);
        let records = self.records(self.clouds[computer]);
        let stranger = records
            .get(&other)
            .is_some_and(|links| links.members.keys().any(|one| *one != member));
        self.folders[mine].careful = !same || self.folders[mine].careful && !stranger;
        if same {
            let meant = |at: &usize| *at == mine || all.contains(at) || others.contains(at);
            self.cuts
                .retain(|cut| !meant(&cut.one) && !cut.others.iter().any(meant));
            // Everyone who ever had facts in that collection is meant.
            let cloud = self.clouds[computer];
            for at in 0..self.folders.len() {
                let near = self.clouds[self.folders[at].computer] == cloud;
                let named = self.named.contains(&(cloud, other.clone(), at));
                let meant = named || self.known(cloud, &other, at) || near && others.contains(&at);
                if at != mine && meant {
                    self.link(mine, at);
                    self.proven.insert((cloud, mine, at));
                }
            }
        } else {
            self.cut(mine, others);
        }
        true
    }

    /// Whether the collection holds a fact of this folder in a cloud or on a computer that uses it.
    fn known(&self, cloud: usize, collection: &str, folder: usize) -> bool {
        let words: Vec<_> = self.folders[folder]
            .facts
            .iter()
            .map(|(word, _)| word)
            .collect();
        let users = self.computers.iter().zip(&self.clouds);
        let mut users = users.filter(|(_, uses)| **uses == cloud);
        users.any(|(computer, _)| {
            let store = RagStore::open(computer.root.path()).unwrap();
            let claims = store.load_collection_claims(collection).unwrap_or_default();
            claims.iter().any(|claim| {
                words
                    .iter()
                    .any(|word| claim.normalized_fact.contains(*word))
            }) || computer
                .world
                .database(crate::knowledge::cloud::cost::CloudProvider::Neon)
                .borrow()
                .items
                .values()
                .any(|item| {
                    item.collection_id == collection
                        && words.iter().any(|word| item.content.contains(*word))
                })
        })
    }

    fn cut(&mut self, one: usize, others: Vec<usize>) {
        let others = others.into_iter().filter(|other| *other != one).collect();
        self.cuts.push(Cut {
            said: true,
            cloud: self.clouds[self.folders[one].computer],
            step: self.step,
            one,
            others,
        });
    }

    fn separate(&mut self, folder: usize) {
        let Some(collection) = self.collection(folder) else {
            return;
        };
        let others = self.members(&collection);
        let (computer, path) = {
            let one = &self.folders[folder];
            (one.computer, one.path.display().to_string())
        };
        let line = format!("separate --target {path} --confirm yes");
        let done = self.computers[computer].run(&line);
        self.say(&format!("folder {folder} separates: {}", done.code));
        assert_eq!(done.exit_code, 0, "{}\n{}", done.message, self.log);
        if done.code == "hive.cloud-separated" {
            self.folders[folder].careful = true;
            self.cut(folder, others);
        }
    }

    /// The folder goes to another place; Hive meets it there as a new project.
    fn move_folder(&mut self, folder: usize) {
        let (computer, old) = (
            self.folders[folder].computer,
            self.folders[folder].path.clone(),
        );
        let new = self.computers[computer].place(&format!("moved{}", self.step));
        let new = new.join(old.file_name().unwrap());
        fs::rename(&old, &new).unwrap();
        self.folders[folder].listed = false;
        let next = self.add(computer, canonical_root(&new).unwrap());
        self.say(&format!("folder {folder} moves and is {next} now"));
    }

    fn lose_list(&mut self, computer: usize) {
        let list = self.computers[computer]
            .root
            .path()
            .join(".hive/config/projects.yml");
        let _ = fs::remove_file(list);
        self.set_up_again(computer);
        self.say(&format!("computer {computer} lost its project list"));
    }

    fn set_up_again(&mut self, computer: usize) {
        for folder in self
            .folders
            .iter()
            .filter(|one| one.computer == computer && one.listed)
        {
            self.computers[computer].set_up(&folder.path);
        }
    }

    fn reconnect(&mut self, computer: usize) {
        self.say(&format!("computer {computer} connects again"));
        let one = &mut self.computers[computer];
        assert_eq!(one.run("disconnect").code, "hive.cloud-disconnected");
        self.connect(computer);
    }

    /// Go on with another cloud, which another account of the user has.
    fn change_cloud(&mut self, computer: usize) {
        let old = self.clouds[computer];
        let new = 1 - old;
        self.say(&format!("computer {computer} goes to cloud {new}"));
        let one = &mut self.computers[computer];
        assert_eq!(one.run("disconnect").code, "hive.cloud-disconnected");
        one.use_account_of(&self.accounts[new]);
        self.clouds[computer] = new;
        // It brings its copies of all projects. They prove nothing there: what identifies a
        // folder can only its own computer say, because the address can be another one by now.
        self.connect(computer);
    }

    fn connect(&mut self, computer: usize) {
        let before = self.names_on(computer);
        let one = &mut self.computers[computer];
        let mut screen = one.join("neon");
        while one.records().connection().is_none() {
            screen = one.choose(&screen, 0);
        }
        // Connecting already syncs once.
        self.note_names(computer, &before);
        self.sync(computer);
    }

    fn save(&mut self, computer: usize) {
        let place = tempfile::tempdir().unwrap();
        for name in ["config", "knowledge"] {
            let from = self.computers[computer]
                .root
                .path()
                .join(".hive")
                .join(name);
            copy_tree(&from, &place.path().join(name));
        }
        let careful = (0..self.folders.len()).filter(|at| self.folders[*at].careful);
        let careful = careful.collect();
        self.saved.insert(computer, (place, self.step, careful));
        self.say(&format!("computer {computer} makes a backup"));
    }

    /// Put the knowledge back to the last backup. Facts from after it can be gone.
    fn restore(&mut self, computer: usize) {
        let Some((place, step, careful)) = self.saved.remove(&computer) else {
            return;
        };
        let root = self.computers[computer].root.path().to_path_buf();
        for name in ["config/collections.yml", "config/projects.yml"] {
            let (from, to) = (place.path().join(name), root.join(".hive").join(name));
            if from.is_file() {
                fs::copy(from, to).unwrap();
            } else {
                let _ = fs::remove_file(to);
            }
        }
        let claims = root.join(".hive/knowledge/Claims");
        fs::remove_dir_all(&claims).unwrap();
        let saved = place.path().join("knowledge/Claims");
        if saved.exists() {
            copy_tree(&saved, &claims);
        }
        RagStore::open(&root).unwrap().rebuild().unwrap();
        super::super::super::command::compare_again(&root);
        for (at, folder) in self
            .folders
            .iter_mut()
            .enumerate()
            .filter(|(_, one)| one.computer == computer)
        {
            // The backup is older than a later answer.
            folder.careful = careful.contains(&at);
            folder.facts.retain(|(_, learned)| *learned <= step);
        }
        self.set_up_again(computer);
        self.say(&format!("computer {computer} goes back to step {step}"));
    }

    fn shown(&self, folder: usize) -> Option<Vec<String>> {
        self.collection(folder)?;
        let one = &self.folders[folder];
        Some(self.computers[one.computer].facts(&one.path))
    }

    /// Where every folder is and what it shows, for a failure report.
    fn report(&mut self) {
        let mut text = String::new();
        for at in 0..self.folders.len() {
            if let (Some(id), Some(shown)) = (self.collection(at), self.shown(at)) {
                let words: Vec<_> = shown
                    .iter()
                    .filter_map(|fact| fact.split('x').next())
                    .collect();
                let _ = write!(text, " {at}@{}[{}]", &id[11..15], words.join(","));
            }
        }
        self.say(&format!("   {text}"));
    }

    /// No fact is visible without a reason.
    fn check(&self) {
        for (at, _) in self
            .folders
            .iter()
            .enumerate()
            .filter(|(_, one)| one.listed)
        {
            let Some(shown) = self.shown(at) else {
                continue;
            };
            let has = |word: &str| shown.iter().any(|fact| fact.contains(word));
            for (other, folder) in self.folders.iter().enumerate() {
                for (word, learned) in &folder.facts {
                    if other == at || !has(word) {
                        continue;
                    }
                    assert!(
                        self.linked[at].contains(&other),
                        "folder {at} shows {word} of {other} without a reason\n{}",
                        self.log
                    );
                    let after_cut = self.cuts.iter().any(|cut| {
                        *learned > cut.step
                            && (cut.one == at && cut.others.contains(&other)
                                || cut.one == other && cut.others.contains(&at))
                    });
                    assert!(
                        !after_cut,
                        "folder {at} shows {word} of {other} after they were separated\n{}",
                        self.log
                    );
                }
            }
        }
    }

    fn step(&mut self) {
        self.step += 1;
        let computer = self.dice.roll(self.computers.len());
        if self.folders.len() < 2 {
            return self.new_folder();
        }
        self.report();
        match self.dice.roll(48) {
            0..=2 if self.folders.len() < 7 => self.new_folder(),
            3..=8 => {
                if let Some(folder) = self.pick() {
                    self.note(folder);
                }
            }
            9..=12 => {
                if let Some(folder) = self.pick() {
                    self.change_repository(folder);
                }
            }
            13..=17 => {
                let same = self.dice.roll(2) == 0;
                self.answer(computer, same);
            }
            18..=19 => {
                if let Some(folder) = self.pick() {
                    self.separate(folder);
                }
            }
            20 => {
                if let Some(folder) = self.pick() {
                    self.move_folder(folder);
                }
            }
            21 => self.lose_list(computer),
            22 if self.dice.roll(2) == 0 => self.change_cloud(computer),
            22 => self.reconnect(computer),
            23 => self.save(computer),
            24 => self.restore(computer),
            25 => self.set_up_again(computer),
            40..=41 => self.change_cloud(computer),
            42..=43 => {
                self.sync_until(computer, Reach::Cut);
            }
            44..=45 => {
                self.sync_until(computer, Reach::Files);
            }
            46 => self.grow_old(computer),
            _ => {
                self.sync(computer);
            }
        }
    }

    /// Everybody syncs and answers until nothing is open.
    fn settle(&mut self) {
        for computer in 0..self.computers.len() {
            self.sync(computer);
        }
        // Whatever changed its address before must not hand these on.
        self.step += 1;
        for folder in 0..self.folders.len() {
            if self.folders[folder].listed {
                self.note(folder);
            }
        }
        for round in 0.. {
            self.step += 1;
            assert!(round < 25, "no end\n{}", self.log);
            let mut busy = false;
            for computer in 0..self.computers.len() {
                busy |= self.sync(computer) > 0;
            }
            self.report();
            for computer in 0..self.computers.len() {
                let same = self.dice.roll(2) == 0;
                busy |= self.answer(computer, same);
            }
            if !busy {
                break;
            }
        }
        for (at, folder) in self
            .folders
            .iter()
            .enumerate()
            .filter(|(_, one)| one.listed)
        {
            let shown = self.shown(at).unwrap();
            for (word, _) in &folder.facts {
                let count = shown.iter().filter(|fact| fact.contains(word)).count();
                assert_eq!(count, 1, "{word} in folder {at}: {shown:?}\n{}", self.log);
            }
        }
        let all: Vec<_> = self
            .computers
            .iter()
            .map(|computer| {
                let store = RagStore::open(computer.root.path()).unwrap();
                let mut found = BTreeMap::new();
                for record in computer.registry() {
                    let claims = store.load_collection_claims(&record.collection_id).unwrap();
                    let mut facts: Vec<_> = claims
                        .into_iter()
                        .map(|claim| (claim.claim_id, claim.digest))
                        .collect();
                    facts.sort();
                    found.insert(record.collection_id, facts);
                }
                found
            })
            .collect();
        for (at, found) in all.iter().enumerate() {
            let same = (0..at).find(|other| self.clouds[*other] == self.clouds[at]);
            if let Some(same) = same {
                assert_eq!(&all[same], found, "the computers differ\n{}", self.log);
            }
        }
    }
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// `usual` holds orders that once broke a promise.
fn play(usual: &[u64], count: usize) {
    let first = number("HIVE_RANDOM_FIRST").unwrap_or(1);
    let seeds: Vec<_> = match number("HIVE_RANDOM_SEEDS") {
        Some(many) => (first..first + many).collect(),
        None => usual.to_vec(),
    };
    let play_one = move |seed: &u64| {
        let mut world = World::new(*seed, count);
        world.say(&format!("seed {seed} with {count} computers"));
        for _ in 0..35 {
            world.step();
        }
        world.settle();
    };
    let failed = std::thread::scope(|scope| {
        let lanes: Vec<_> = seeds
            .chunks(seeds.len().div_ceil(6).max(1))
            .map(|seeds| {
                // Every failure prints its own order first, and the next order goes on.
                let failed = |seed: &&u64| std::panic::catch_unwind(|| play_one(seed)).is_err();
                scope.spawn(move || seeds.iter().filter(failed).count())
            })
            .collect();
        lanes
            .into_iter()
            .map(|lane| lane.join().unwrap())
            .sum::<usize>()
    });
    assert_eq!(failed, 0, "orders that broke a promise");
}

#[test]
fn two_computers_in_any_order_keep_the_promises() {
    play(&[1, 17, 1021, 1077], 2);
}

#[test]
fn three_computers_in_any_order_keep_the_promises() {
    play(&[4090, 5038, 10_047], 3);
}
