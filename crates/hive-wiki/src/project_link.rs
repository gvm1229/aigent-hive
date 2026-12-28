//! Which project of one computer is which project of another one (OV170-411, ADR-0036).
//!
//! A project ID comes from the folder path, so the same project has another ID on every
//! computer. What both computers can compare travels as reserved aliases of the collection
//! record: an older Hive keeps aliases it does not know, so it can neither fail on them nor
//! lose them. This module reads and compares them and moves a project into the collection it
//! shares with the other computers. It runs no Git and opens no connection.
//!
//! Everything about a connection belongs to one cloud. A record here tells which one, and
//! [`enter_cloud`] puts it away before another cloud is compared.

use crate::collection::{
    derive_collection_id, CollectionKind, CollectionRecord, CollectionRegistry, CollectionState,
};
use crate::rag::{claim_digest, is_retired, render_claim_markdown, CanonicalClaim};
use crate::shared::{load_project_registry_metadata, ProjectRegistry, PROJECT_REGISTRY_RELATIVE};
use crate::store::{claim_locator, rag_error, registry_bytes};
use crate::store::{RagStore, COLLECTION_REGISTRY_RELATIVE};
use crate::{CapabilityKnowledgeLock, WikiError};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Sorts behind names people type, so an older Hive does not show one as a project name.
const PREFIX: &str = "zz-hive-";
/// A computer with a folder of this project, followed by what identifies that folder.
const MEMBER: &str = "zz-hive-at-";
/// A computer whose user took its folder out of this project.
const LEFT: &str = "zz-hive-out-";
/// What the user or an earlier connection says about another collection.
const SAME: &str = "zz-hive-is-";
const ASK: &str = "zz-hive-ask-";
const NOT_SAME: &str = "zz-hive-not-";
/// A folder here uses, or used, this collection. Says nothing about any cloud.
const HERE: &str = "zz-hive-here";
/// The collection arrived from another computer and no folder here owned it.
const ELSEWHERE: &str = "zz-hive-elsewhere";
/// The project of this collection moved to the shared collection.
const MOVED: &str = "zz-hive-moved";
/// The collection this folder had before it joined.
const FROM: &str = "zz-hive-from-";
/// The folder that used this collection last, as a digest of its path.
const FOLDER: &str = "zz-hive-folder-";
/// The user once called the folder here another project, or took it out of one. From then on
/// evidence alone connects it in no cloud, until the user says that it is the same as some project.
/// It names no project, connects nothing and moves nothing.
const CAREFUL: &str = "zz-hive-careful";
/// The cloud that the marks of this record are about, as a digest. Only [`HERE`],
/// [`ELSEWHERE`], [`FOLDER`] and [`CAREFUL`] say nothing about a cloud.
const CLOUD: &str = "zz-hive-cloud-";
const LOCAL_MARKS: [&str; 4] = [HERE, ELSEWHERE, MOVED, CAREFUL];
const LOCAL_PREFIXES: [&str; 3] = [FROM, FOLDER, CLOUD];
const COLLECTION_PREFIX: &str = "collection-";

/// Whether Hive wrote this alias to recognize a project. People never see or type one.
#[must_use]
pub fn is_link_alias(alias: &str) -> bool {
    alias.starts_with(PREFIX)
}

/// Whether an alias may leave this computer.
pub(crate) fn may_travel(alias: &str) -> bool {
    !LOCAL_MARKS.contains(&alias)
        && !LOCAL_PREFIXES
            .iter()
            .any(|prefix| alias.starts_with(prefix))
}

/// What identifies one project folder, as digests.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectEvidence {
    /// First commit, remote address and folder inside the repository together.
    #[serde(default)]
    pub keys: BTreeSet<String>,
    /// First commit and folder inside the repository.
    #[serde(default)]
    pub roots: BTreeSet<String>,
    /// Folder name.
    #[serde(default)]
    pub name: Option<String>,
}

impl ProjectEvidence {
    fn shares_key(&self, other: &Self) -> bool {
        !self.keys.is_disjoint(&other.keys)
    }

    /// One text for exactly this evidence. An answer of the user counts only for it.
    #[must_use]
    pub fn digest(&self) -> String {
        let list = |values: &BTreeSet<String>| values.iter().cloned().collect::<Vec<_>>().join(",");
        let name = self.name.as_deref().unwrap_or_default();
        sha256_digest(format!("{}\0{}\0{name}", list(&self.keys), list(&self.roots)).as_bytes())
    }

    /// Whether a folder with the evidence `now` can still be the one that was accepted with
    /// `self`. `others` are the folders of the other computers in the same project.
    fn still(&self, now: &Self, others: &[&Self]) -> bool {
        if self == now || others.is_empty() {
            return true;
        }
        if !self.keys.is_empty() {
            return self.shares_key(now);
        }
        if !now.keys.is_empty() && others.iter().any(|other| !other.keys.is_empty()) {
            return false;
        }
        if !self.roots.is_empty() {
            return !self.roots.is_disjoint(&now.roots);
        }
        if !now.roots.is_empty() && others.iter().any(|other| !other.roots.is_empty()) {
            return false;
        }
        self.name == now.name
    }
}

/// What is known about two collections. Of two statements the later one counts, and of two
/// equally late ones the more careful one.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ProjectAnswer {
    /// They are one project.
    Same,
    /// Equal evidence is not enough here; the user decides.
    Ask,
    /// They are different projects.
    Different,
}

/// The reserved aliases of one collection record.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // Each one is a separate mark of the record.
pub struct ProjectLinks {
    /// The computers with a folder of this project.
    pub members: BTreeMap<String, ProjectEvidence>,
    /// Computers that left, with the number of the latest time.
    pub left: BTreeMap<String, u32>,
    /// Statements about other collections, each with its number.
    pub answers: BTreeMap<String, (u32, ProjectAnswer)>,
    /// See [`HERE`].
    pub here: bool,
    /// See [`ELSEWHERE`].
    pub elsewhere: bool,
    /// See [`MOVED`].
    pub moved: bool,
    /// See [`CAREFUL`].
    pub careful: bool,
    /// See [`FROM`].
    pub from: Option<String>,
    /// See [`FOLDER`].
    folder: Option<String>,
    /// See [`CLOUD`].
    pub cloud: Option<String>,
    /// Marks of a newer Hive.
    unknown: BTreeSet<String>,
}

/// What two records say about each other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectRelation {
    /// The same repository address and history, or the user said so.
    Same,
    /// Something matches, but a fork, a copy or an equal name would match too.
    Unsure,
    /// Nothing matches, or the user said no.
    Different,
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl ProjectLinks {
    /// Read the marks of a record.
    #[must_use]
    pub fn of(record: &CollectionRecord) -> Self {
        Self::read(&record.aliases)
    }

    /// Read the marks of the aliases of a cloud record.
    #[must_use]
    pub fn from_aliases(aliases: &[String]) -> Self {
        Self::read(aliases)
    }

    pub(crate) fn read(aliases: &[String]) -> Self {
        let mut links = Self::default();
        for alias in aliases.iter().filter(|alias| is_link_alias(alias)) {
            if links.note(alias).is_none() {
                links.unknown.insert(alias.clone());
            }
        }
        links
    }

    fn note(&mut self, alias: &str) -> Option<()> {
        match alias {
            HERE => self.here = true,
            ELSEWHERE => self.elsewhere = true,
            MOVED => self.moved = true,
            CAREFUL => self.careful = true,
            _ => {
                if let Some(rest) = alias.strip_prefix(MEMBER) {
                    let (member, value) = rest.split_at_checked(16)?;
                    if !is_hex(member, 16) {
                        return None;
                    }
                    let value = match value {
                        "" => None,
                        value => {
                            let (kind, digest) = value.split_at_checked(2)?;
                            is_hex(digest, 64).then_some(())?;
                            matches!(kind, "-k" | "-r" | "-n").then_some(())?;
                            Some((kind, digest.to_owned()))
                        }
                    };
                    let known = self.members.entry(member.to_owned()).or_default();
                    match value {
                        Some(("-k", digest)) => {
                            known.keys.insert(digest);
                        }
                        Some(("-r", digest)) => {
                            known.roots.insert(digest);
                        }
                        Some((_, digest)) => known.name = Some(digest),
                        None => {}
                    }
                } else if let Some(rest) = alias.strip_prefix(LEFT) {
                    let (member, number) = rest.split_once('-')?;
                    is_hex(member, 16).then_some(())?;
                    let number: u32 = number.parse().ok()?;
                    let known = self.left.entry(member.to_owned()).or_default();
                    *known = number.max(*known);
                } else if let Some(digest) = alias.strip_prefix(FROM) {
                    is_hex(digest, 64).then_some(())?;
                    self.from = Some(format!("{COLLECTION_PREFIX}{digest}"));
                } else if let Some(digest) = alias.strip_prefix(FOLDER) {
                    is_hex(digest, 64).then_some(())?;
                    self.folder = Some(digest.to_owned());
                } else if let Some(digest) = alias.strip_prefix(CLOUD) {
                    is_hex(digest, 64).then_some(())?;
                    self.cloud = Some(digest.to_owned());
                } else {
                    let (answer, rest) = [
                        (SAME, ProjectAnswer::Same),
                        (ASK, ProjectAnswer::Ask),
                        (NOT_SAME, ProjectAnswer::Different),
                    ]
                    .into_iter()
                    .find_map(|(prefix, answer)| Some((answer, alias.strip_prefix(prefix)?)))?;
                    let (digest, number) = rest.split_once('-')?;
                    is_hex(digest, 64).then_some(())?;
                    let said = (number.parse().ok()?, answer);
                    self.hear(&format!("{COLLECTION_PREFIX}{digest}"), said);
                }
            }
        }
        Some(())
    }

    fn hear(&mut self, other: &str, said: (u32, ProjectAnswer)) {
        let known = self.answers.entry(other.to_owned()).or_insert(said);
        *known = said.max(*known);
    }

    fn aliases(&self) -> Vec<String> {
        let mut aliases = Vec::new();
        for (member, evidence) in &self.members {
            aliases.push(format!("{MEMBER}{member}"));
            aliases.extend(
                evidence
                    .keys
                    .iter()
                    .map(|key| format!("{MEMBER}{member}-k{key}")),
            );
            aliases.extend(
                evidence
                    .roots
                    .iter()
                    .map(|root| format!("{MEMBER}{member}-r{root}")),
            );
            aliases.extend(
                evidence
                    .name
                    .iter()
                    .map(|name| format!("{MEMBER}{member}-n{name}")),
            );
        }
        for (member, number) in &self.left {
            aliases.push(format!("{LEFT}{member}-{number}"));
        }
        let bare = |id: &str| id.trim_start_matches(COLLECTION_PREFIX).to_owned();
        for (other, (number, answer)) in &self.answers {
            let prefix = match answer {
                ProjectAnswer::Same => SAME,
                ProjectAnswer::Ask => ASK,
                ProjectAnswer::Different => NOT_SAME,
            };
            aliases.push(format!("{prefix}{}-{number}", bare(other)));
        }
        for (mark, set) in [
            (HERE, self.here),
            (ELSEWHERE, self.elsewhere),
            (MOVED, self.moved),
            (CAREFUL, self.careful),
        ] {
            if set {
                aliases.push(mark.to_owned());
            }
        }
        aliases.extend(self.from.iter().map(|from| format!("{FROM}{}", bare(from))));
        aliases.extend(self.folder.iter().map(|folder| format!("{FOLDER}{folder}")));
        aliases.extend(self.cloud.iter().map(|cloud| format!("{CLOUD}{cloud}")));
        aliases.extend(self.unknown.iter().cloned());
        aliases
    }

    /// Replace the marks of `record` and keep every other alias.
    pub fn write(&self, record: &mut CollectionRecord) {
        self.write_aliases(&mut record.aliases);
    }

    pub(crate) fn write_aliases(&self, aliases: &mut Vec<String>) {
        aliases.retain(|alias| !is_link_alias(alias));
        aliases.extend(self.aliases());
    }

    /// Take away everything that is about one cloud.
    fn split_cloud(&mut self) -> Self {
        let alone = Self {
            here: self.here,
            elsewhere: self.elsewhere,
            careful: self.careful,
            folder: self.folder.take(),
            ..Self::default()
        };
        let about = std::mem::replace(self, alone);
        Self {
            here: false,
            elsewhere: false,
            careful: false,
            ..about
        }
    }

    /// Remember that the project in `folder` uses this collection, so it is found again after the
    /// list of projects was lost.
    pub fn remember_folder(&mut self, folder: &str) {
        self.folder = Some(folder_mark(folder));
    }

    /// Whether these addresses with their history prove the same project: some folder of it has one
    /// of them, and every folder of it says its address. One without can belong to a user who kept
    /// it apart from just such a project ([`CAREFUL`]), so only an answer can add to that project.
    #[must_use]
    pub fn proves(&self, keys: &BTreeSet<String>) -> bool {
        self.speaks_for_all()
            && self
                .members
                .values()
                .any(|known| !known.keys.is_disjoint(keys))
    }

    fn speaks_for_all(&self) -> bool {
        self.members.values().all(|known| !known.keys.is_empty())
    }

    /// Say something about `other` that counts from now on.
    fn say(&mut self, other: &str, answer: ProjectAnswer, after: u32) {
        let number = after.saturating_add(1);
        self.answers.insert(other.to_owned(), (number, answer));
    }

    /// Take over what `other` says about more collections and about computers that left.
    fn hear_all(&mut self, other: &Self) {
        for (id, said) in &other.answers {
            self.hear(id, *said);
        }
        self.hear_left(other);
    }

    /// Take over what `other` says about computers that left.
    pub fn hear_left(&mut self, other: &Self) {
        for (member, number) in &other.left {
            let known = self.left.entry(member.clone()).or_default();
            *known = (*known).max(*number);
        }
    }
}

/// What this computer knows about its connections in every cloud it is not using now: the marks
/// of each collection by cloud.
pub type SavedLinks = BTreeMap<String, BTreeMap<String, Vec<String>>>;

fn is_project(record: &CollectionRecord) -> bool {
    matches!(
        record.kind,
        CollectionKind::RegisteredProject | CollectionKind::Directory
    )
}

/// Put the marks of other clouds away into `saved` and bring back those of `cloud`. What was
/// said, proven or connected in one cloud never counts in another one, because its names can mean
/// other projects there and its computers can be others. Save `saved` before the registry.
pub fn enter_cloud(registry: &mut CollectionRegistry, cloud: &str, saved: &mut SavedLinks) {
    let records = registry.collections.iter_mut();
    for record in records.filter(|record| is_project(record)) {
        let mut links = ProjectLinks::of(record);
        if links.cloud.as_deref() == Some(cloud) {
            continue;
        }
        let id = &record.collection_id;
        let mut before = links.split_cloud();
        if let Some(old) = before.cloud.take() {
            let known = saved.entry(old).or_default();
            if let Some(earlier) = known.get(id) {
                // A backup can bring back an older record.
                before.hear_all(&ProjectLinks::read(earlier));
            }
            known.insert(id.clone(), before.aliases());
        }
        let back = saved.get(cloud).and_then(|known| known.get(id));
        let back = back.map_or_else(ProjectLinks::default, |aliases| ProjectLinks::read(aliases));
        ProjectLinks {
            // The cloud names them again. Here they would only suggest that a copy without a folder
            // still is what this cloud knows, although another cloud can have filled it since.
            members: BTreeMap::new(),
            moved: back.moved && !links.here,
            here: links.here,
            elsewhere: links.elsewhere,
            careful: links.careful,
            folder: links.folder,
            cloud: Some(cloud.to_owned()),
            ..back
        }
        .write(record);
    }
}

/// The project records of a registry, read once, with what can connect two of them. Every
/// comparison looks only at records that have something in common.
pub struct ProjectIndex<'a> {
    records: Vec<&'a CollectionRecord>,
    links: Vec<ProjectLinks>,
    places: BTreeMap<&'a str, usize>,
    /// Records by address, by history and by folder name.
    keys: BTreeMap<String, Vec<usize>>,
    roots: BTreeMap<String, Vec<usize>>,
    names: BTreeMap<String, Vec<usize>>,
    /// Records with a statement about each other.
    stated: Vec<BTreeSet<usize>>,
    compared: Cell<usize>,
}

impl<'a> ProjectIndex<'a> {
    /// Read every project of `records`.
    #[must_use]
    pub fn new(records: impl IntoIterator<Item = &'a CollectionRecord>) -> Self {
        let records = records
            .into_iter()
            .filter(|record| is_project(record))
            .collect::<Vec<_>>();
        let links = records
            .iter()
            .map(|record| ProjectLinks::of(record))
            .collect::<Vec<_>>();
        let places = records
            .iter()
            .enumerate()
            .map(|(at, record)| (record.collection_id.as_str(), at))
            .collect::<BTreeMap<_, _>>();
        let mut stated = vec![BTreeSet::new(); records.len()];
        let (mut keys, mut roots, mut names) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        for (at, known) in links.iter().enumerate() {
            for other in known.answers.keys() {
                if let Some(other) = places.get(other.as_str()).filter(|other| **other != at) {
                    stated[at].insert(*other);
                    stated[*other].insert(at);
                }
            }
            for evidence in known.members.values() {
                for (marks, list) in [
                    (&evidence.keys, &mut keys),
                    (&evidence.roots, &mut roots),
                    (&evidence.name.iter().cloned().collect(), &mut names),
                ] {
                    for mark in marks {
                        let list: &mut Vec<usize> = list.entry(mark.clone()).or_default();
                        if list.last() != Some(&at) {
                            list.push(at);
                        }
                    }
                }
            }
        }
        Self {
            records,
            links,
            places,
            keys,
            roots,
            names,
            stated,
            compared: Cell::new(0),
        }
    }

    /// The place of a collection in this index.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<usize> {
        self.places.get(id).copied()
    }

    /// Every place, in the order of the registry.
    pub fn places(&self) -> std::ops::Range<usize> {
        0..self.records.len()
    }

    /// The record at a place.
    #[must_use]
    pub fn record(&self, at: usize) -> &'a CollectionRecord {
        self.records[at]
    }

    /// The marks of the record at a place.
    #[must_use]
    pub fn links(&self, at: usize) -> &ProjectLinks {
        &self.links[at]
    }

    /// How many pairs were compared, for tests: time is no measure on a busy computer.
    #[must_use]
    pub fn compared(&self) -> usize {
        self.compared.get()
    }

    /// The latest statement about two collections, from either record.
    fn said(&self, left: usize, right: usize) -> Option<(u32, ProjectAnswer)> {
        let about = |one: usize, other: usize| {
            let id = &self.records[other].collection_id;
            self.links[one].answers.get(id).copied()
        };
        self.compared.set(self.compared.get() + 1);
        about(left, right).max(about(right, left))
    }

    /// Compare two different collections.
    #[must_use]
    pub fn relation(&self, left: usize, right: usize) -> ProjectRelation {
        if self.records[left].kind != self.records[right].kind {
            return ProjectRelation::Different;
        }
        match self.said(left, right) {
            Some((_, ProjectAnswer::Same)) => return ProjectRelation::Same,
            Some((_, ProjectAnswer::Ask)) => return ProjectRelation::Unsure,
            Some((_, ProjectAnswer::Different)) => return ProjectRelation::Different,
            None => {}
        }
        let pairs = || {
            let theirs = &self.links[right].members;
            self.links[left]
                .members
                .values()
                .flat_map(move |mine| theirs.values().map(move |other| (mine, other)))
        };
        let shared = pairs().any(|(mine, other)| mine.shares_key(other));
        let (mine, theirs) = (&self.links[left], &self.links[right]);
        if shared && mine.speaks_for_all() && theirs.speaks_for_all() {
            return ProjectRelation::Same;
        }
        let close = shared
            || pairs().any(|(mine, other)| {
                let one_without_history = mine.roots.is_empty() || other.roots.is_empty();
                let same_name = mine.name.is_some() && mine.name == other.name;
                !mine.roots.is_disjoint(&other.roots) || (one_without_history && same_name)
            });
        if close {
            ProjectRelation::Unsure
        } else {
            ProjectRelation::Different
        }
    }

    /// Whether something was said about two collections that keeps them apart, at least for now.
    fn kept_apart(&self, left: usize, right: usize) -> bool {
        let said = self.said(left, right);
        said.is_some_and(|(_, answer)| answer != ProjectAnswer::Same)
    }

    /// Whether the latest statement calls two collections different projects.
    #[must_use]
    pub fn refused(&self, left: usize, right: usize) -> bool {
        matches!(self.said(left, right), Some((_, ProjectAnswer::Different)))
    }

    fn sharing<'b>(
        &'b self,
        at: usize,
        list: &'b BTreeMap<String, Vec<usize>>,
        marks: fn(&ProjectEvidence) -> Vec<&String>,
    ) -> impl Iterator<Item = usize> + 'b {
        self.links[at]
            .members
            .values()
            .flat_map(marks)
            .filter_map(|mark| list.get(mark))
            .flatten()
            .copied()
            .filter(move |other| *other != at)
    }

    /// Records that could be certainly the same project as the one at `at`.
    fn close(&self, at: usize) -> BTreeSet<usize> {
        self.sharing(at, &self.keys, |evidence| evidence.keys.iter().collect())
            .chain(self.stated[at].iter().copied())
            .collect()
    }

    /// Every record that has anything in common with the one at `at`. All others are different
    /// projects.
    #[must_use]
    pub fn related(&self, at: usize) -> BTreeSet<usize> {
        let mut found = self.close(at);
        found.extend(self.sharing(at, &self.roots, |evidence| evidence.roots.iter().collect()));
        found.extend(self.sharing(at, &self.names, |evidence| evidence.name.iter().collect()));
        found
    }

    /// Collections that statements call one project. None of them is kept apart from another one.
    fn stated_group(&self, start: usize, allowed: &dyn Fn(usize) -> bool) -> Vec<usize> {
        let mut group = vec![start];
        let mut next = 0;
        while next < group.len() {
            let from = group[next];
            next += 1;
            for other in &self.stated[from] {
                if allowed(*other)
                    && matches!(self.said(from, *other), Some((_, ProjectAnswer::Same)))
                    && group
                        .iter()
                        .all(|one| one != other && !self.kept_apart(*one, *other))
                {
                    group.push(*other);
                }
            }
        }
        group
    }

    /// Every collection that is certainly the same project as `start`, itself included. Only
    /// those that are `allowed` take part.
    ///
    /// Statements come first. Equal evidence connects two of these groups only when it fits no
    /// other group that is kept apart from one of them: then one repository belongs to two
    /// projects, and only the user can tell which one is meant. Every computer finds the same
    /// groups.
    #[must_use]
    pub fn same_project(&self, start: usize, allowed: &dyn Fn(usize) -> bool) -> Vec<usize> {
        // Nothing outside of these can connect with `start`, not even over others.
        let mut reach = BTreeSet::from([start]);
        let mut next = vec![start];
        while let Some(at) = next.pop() {
            for other in self.close(at) {
                if allowed(other) && reach.insert(other) {
                    next.push(other);
                }
            }
        }
        let mut groups = vec![self.stated_group(start, allowed)];
        for at in &reach {
            if !groups.iter().flatten().any(|known| known == at) {
                let free = |one: usize| {
                    allowed(one) && !groups.iter().flatten().any(|known| *known == one)
                };
                groups.push(self.stated_group(*at, &free));
            }
        }
        let any = |one: usize, other: usize, test: &dyn Fn(usize, usize) -> bool| {
            let pairs = |left: &usize| groups[other].iter().any(|right| test(*left, *right));
            groups[one].iter().any(pairs)
        };
        let count = groups.len();
        let mut apart = vec![vec![false; count]; count];
        let mut close = vec![vec![false; count]; count];
        for one in 0..count {
            for other in one + 1..count {
                let kept_apart = any(one, other, &|left, right| self.kept_apart(left, right));
                let same = !kept_apart
                    && any(one, other, &|left, right| {
                        self.relation(left, right) == ProjectRelation::Same
                    });
                (apart[one][other], apart[other][one]) = (kept_apart, kept_apart);
                (close[one][other], close[other][one]) = (same, same);
            }
        }
        let connects = |one: usize, other: usize| {
            close[one][other]
                && (0..count).all(|third| {
                    !(close[one][third] && apart[third][other]
                        || close[other][third] && apart[third][one])
                })
        };
        let mut found = vec![0];
        let mut next = 0;
        while next < found.len() {
            let from = found[next];
            next += 1;
            for other in 0..count {
                if !found.contains(&other) && connects(from, other) {
                    found.push(other);
                }
            }
        }
        let contradiction = found
            .iter()
            .any(|one| found.iter().any(|other| apart[*one][*other]));
        if contradiction {
            found.truncate(1);
        }
        found
            .into_iter()
            .flat_map(|at| groups[at].clone())
            .collect()
    }
}

/// The latest statement about two collections, from either record.
fn stated(left: &CollectionRecord, right: &CollectionRecord) -> Option<(u32, ProjectAnswer)> {
    let about = |record: &CollectionRecord, other: &str| {
        ProjectLinks::of(record).answers.get(other).copied()
    };
    about(left, &right.collection_id).max(about(right, &left.collection_id))
}

/// Write down what the user said about two collections. It counts more than anything before.
pub fn state(registry: &mut CollectionRegistry, own: &str, other: &str, answer: ProjectAnswer) {
    let find = |id: &str| {
        let mut records = registry.collections.iter();
        records.find(|record| record.collection_id == id)
    };
    let (Some(left), Some(right)) = (find(own), find(other)) else {
        return;
    };
    let before = stated(left, right).map_or(0, |(number, _)| number);
    if let Some(record) = registry
        .collections
        .iter_mut()
        .find(|record| record.collection_id == own)
    {
        let mut links = ProjectLinks::of(record);
        links.say(other, answer, before);
        links.careful = answer != ProjectAnswer::Same;
        links.write(record);
    }
}

/// The user said that the folder of `own` belongs to its project, so evidence counts again.
pub fn trust(registry: &mut CollectionRegistry, own: &str) {
    let mut records = registry.collections.iter_mut();
    if let Some(record) = records.find(|record| record.collection_id == own) {
        let mut links = ProjectLinks::of(record);
        links.careful = false;
        links.write(record);
    }
}

/// What one computer knows about its own project folders during a comparison with one cloud.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CloudProjects {
    /// The cloud that is compared, as in [`ProjectLinks::cloud`].
    pub cloud: String,
    /// This computer in the collection records. Empty: write nothing about it.
    pub member: String,
    /// Names this computer had in earlier connections.
    pub earlier: BTreeSet<String>,
    /// What identifies the folder of each collection now. A folder that cannot be read now is
    /// missing.
    pub evidence: BTreeMap<String, ProjectEvidence>,
    /// The same as of the last time a careful folder belonged to its project in this cloud. Its
    /// entry in the cloud names no address.
    pub seen: BTreeMap<String, ProjectEvidence>,
    /// Collections of this cloud the user or a connection confirmed for the folder here.
    pub confirmed: BTreeMap<String, ConfirmedProject>,
    /// Claims this run removed because another one records the same fact.
    pub merged: BTreeSet<String>,
}

/// The folder with this evidence belongs to the collection.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ConfirmedProject {
    /// [`ProjectEvidence::digest`].
    pub evidence: String,
    /// How often this computer had left the project before.
    pub after: u32,
}

impl CloudProjects {
    fn is_me(&self, member: &str) -> bool {
        member == self.member || self.earlier.contains(member)
    }

    pub(crate) fn mine(&self, links: &ProjectLinks) -> Option<ProjectEvidence> {
        let own = links.members.get(&self.member);
        let earlier = || self.earlier.iter().find_map(|name| links.members.get(name));
        own.or_else(earlier).cloned()
    }

    /// What identified the folder here when this record was written.
    #[must_use]
    pub fn entry(&self, aliases: &[String]) -> Option<ProjectEvidence> {
        self.mine(&ProjectLinks::read(aliases))
    }

    /// How often this computer left the project.
    #[must_use]
    pub fn times_left(&self, links: &ProjectLinks) -> u32 {
        let own = links.left.iter().filter(|(member, _)| self.is_me(member));
        own.map(|(_, number)| *number).max().unwrap_or(0)
    }

    /// The other computers with a folder of this project.
    #[must_use]
    pub fn others<'a>(&self, links: &'a ProjectLinks) -> Vec<&'a ProjectEvidence> {
        let members = links.members.iter();
        members
            .filter(|(member, _)| !self.is_me(member))
            .map(|(_, evidence)| evidence)
            .collect()
    }

    /// Write this computer into the links of its own project, or out of them.
    pub(crate) fn sign(&self, id: &str, links: &mut ProjectLinks, belongs: bool, careful: bool) {
        if self.member.is_empty() {
            return;
        }
        let before = self.mine(links);
        links.members.retain(|member, _| !self.is_me(member));
        if belongs {
            let mut now = self.evidence.get(id).cloned().or(before);
            if let Some(now) = now.as_mut().filter(|_| careful) {
                // Without its address no computer connects it by itself, and nobody hears why.
                now.keys.clear();
            }
            links
                .members
                .insert(self.member.clone(), now.unwrap_or_default());
        }
    }

    /// Whether nothing proves that the folder here belongs to the project the cloud has under
    /// this collection. `last` is this computer's entry as of the last comparison, `agreed` tells
    /// that both sides had this collection already, `apart` that they were kept apart, `careful`
    /// that evidence alone must not connect the folder.
    pub(crate) fn in_doubt(
        &self,
        id: &str,
        cloud: &ProjectLinks,
        last: Option<&ProjectEvidence>,
        agreed: bool,
        apart: bool,
        careful: bool,
    ) -> bool {
        let mine = self.mine(cloud);
        let others = self.others(cloud);
        let Some(now) = self.evidence.get(id) else {
            // The folder cannot be read now, so nothing new can be concluded.
            return mine.is_none() && (apart || !agreed);
        };
        let confirmed = self.confirmed.get(id);
        if confirmed.map_or(0, |known| known.after) < self.times_left(cloud) {
            // The user took this folder out, so its evidence alone does not bring it back.
            return true;
        }
        if confirmed.is_some_and(|known| known.evidence == now.digest()) {
            return false;
        }
        let theirs = ProjectLinks {
            members: cloud
                .members
                .iter()
                .filter(|(member, _)| !self.is_me(member))
                .map(|(member, evidence)| (member.clone(), evidence.clone()))
                .collect(),
            ..ProjectLinks::default()
        };
        let proven = !careful && theirs.proves(&now.keys);
        match mine {
            Some(mine) => {
                // Another computer with a copy of this user folder writes under the same name.
                let same_entry = if careful {
                    mine.roots == now.roots && mine.name == now.name
                } else {
                    mine == *now
                };
                let foreign = last.is_some_and(|last| *last != mine) && !same_entry;
                let before = self.seen.get(id).filter(|_| careful).unwrap_or(&mine);
                foreign || !(before.still(now, &others) || proven)
            }
            // Another computer can have brought what it knew in an earlier cloud, and another
            // folder can have the same path. Nobody says so here, so only the user can.
            None if others.is_empty() => apart || !agreed,
            None => !proven,
        }
    }
}

/// The user kept `record` apart from another project here, and before the cloud heard of it,
/// another computer connected the two. Then the folder here counts as one that left, so the user
/// is asked once more. `said` tells what the cloud says about `record` and another collection.
pub(crate) fn overtaken(
    record: &mut CollectionRecord,
    cloud: &ProjectLinks,
    projects: &CloudProjects,
    said: &dyn Fn(&str) -> Option<(u32, ProjectAnswer)>,
) -> bool {
    if projects.member.is_empty() {
        return false;
    }
    let mut links = ProjectLinks::of(record);
    let mut lost = Vec::new();
    for (other, own) in &links.answers {
        let known = cloud.answers.get(other).copied();
        let now = known.max(said(other));
        if own.1 == ProjectAnswer::Different && known.is_none_or(|known| known < *own) {
            if let Some(now) = now.filter(|now| now.1 == ProjectAnswer::Same && now.0 >= own.0) {
                lost.push((other.clone(), now));
            }
        }
    }
    if lost.is_empty() {
        return false;
    }
    links.answers.extend(lost);
    links.hear_left(cloud);
    let times = projects.times_left(&links).saturating_add(1);
    links.left.insert(projects.member.clone(), times);
    links.write(record);
    true
}

/// Take over what the cloud knows about a project. Its computers are those the cloud names.
pub(crate) fn learn(record: &mut CollectionRecord, cloud: &ProjectLinks) {
    let mut links = ProjectLinks::of(record);
    links.members.clone_from(&cloud.members);
    links.unknown.clone_from(&cloud.unknown);
    links.hear_all(cloud);
    links.write(record);
}

/// Whether a copy of another computer's project here is the project the cloud has.
pub(crate) fn familiar(record: &CollectionRecord, cloud: &ProjectLinks) -> bool {
    let known = ProjectLinks::of(record).members;
    cloud.members.iter().any(|(member, evidence)| {
        known.get(member) == Some(evidence) || known.values().any(|one| one.shares_key(evidence))
    })
}

/// The aliases of a cloud record together with what is known here.
pub(crate) fn joined_aliases(
    cloud: &[String],
    record: &CollectionRecord,
    projects: &CloudProjects,
    belongs: bool,
) -> Vec<String> {
    let mine = ProjectLinks::of(record);
    let mut links = ProjectLinks::read(cloud);
    links.hear_left(&mine);
    if belongs || !mine.here {
        links.hear_all(&mine);
    }
    projects.sign(
        &record.collection_id,
        &mut links,
        belongs && mine.here,
        mine.careful,
    );
    let mut aliases = cloud.to_vec();
    links.write_aliases(&mut aliases);
    aliases.retain(|alias| may_travel(alias));
    aliases.sort();
    aliases.dedup();
    aliases
}

/// Aliases of a record that arrived from another computer over `cloud`.
pub(crate) fn arrived(aliases: Vec<String>, cloud: &str) -> Vec<String> {
    let mut aliases = aliases
        .into_iter()
        .filter(|alias| may_travel(alias))
        .collect::<Vec<_>>();
    aliases.push(ELSEWHERE.to_owned());
    if !cloud.is_empty() {
        aliases.push(format!("{CLOUD}{cloud}"));
    }
    aliases
}

/// A folder uses the collection again, so it neither moved away nor belongs only elsewhere.
pub(crate) fn attached_again(record: &mut CollectionRecord) {
    record.aliases.retain(|alias| alias != MOVED);
}

fn folder_mark(folder: &str) -> String {
    let folder = crate::store::locator_key(folder);
    sha256_digest(format!("hive-project-folder\0{folder}").as_bytes())["sha256:".len()..].to_owned()
}

/// The way of a project that moved: the collections after `id`, up to that of a folder here.
/// Empty when it did not move or nobody here uses it.
pub(crate) fn goes_on_in(registry: &CollectionRegistry, id: &str) -> Vec<String> {
    let index = ProjectIndex::new(&registry.collections);
    let used = |at: usize| index.links(at).here && !index.links(at).moved;
    let Some(start) = index.find(id).filter(|start| !used(*start)) else {
        return Vec::new();
    };
    let group = index.stated_group(start, &|_| true);
    let mut ways = vec![(start, Vec::new())];
    let mut next = 0;
    while next < ways.len() {
        let (from, way) = ways[next].clone();
        next += 1;
        if used(from) {
            return way;
        }
        for at in &group {
            if matches!(index.said(from, *at), Some((_, ProjectAnswer::Same)))
                && ways.iter().all(|(one, _)| one != at)
            {
                let mut way = way.clone();
                way.push(index.record(*at).collection_id.clone());
                ways.push((*at, way));
            }
        }
    }
    Vec::new()
}

fn path_id(root: &Path, attempt: usize) -> Result<String, WikiError> {
    let text = root
        .to_str()
        .ok_or_else(|| WikiError::InvalidInput("project root is not valid UTF-8".to_owned()))?;
    let digest = if attempt == 0 {
        sha256_digest(text.as_bytes())
    } else {
        sha256_digest(format!("hive-project-2\0{attempt}\0{text}").as_bytes())
    };
    Ok(format!("project-{}", &digest["sha256:".len()..][..24]))
}

/// The project list, empty while no project was registered yet.
///
/// # Errors
///
/// Returns an error for an unreadable list.
pub fn listed_projects(user_root: &Path) -> Result<ProjectRegistry, WikiError> {
    if user_root
        .join(PROJECT_REGISTRY_RELATIVE)
        .symlink_metadata()
        .is_err()
    {
        return Ok(ProjectRegistry {
            schema_version: 1,
            projects: Vec::new(),
        });
    }
    load_project_registry_metadata(user_root)
}

/// The project ID a folder gets, or already has.
///
/// A listed folder keeps its ID, also one it shares with another computer. A folder that is
/// missing in the list, for example because the list was lost, goes on with the collection it
/// used last. A new folder gets the ID from its path, unless that ID names a project of another
/// folder or computer.
///
/// # Errors
///
/// Returns an error for an unreadable registry or a path that is not UTF-8.
pub fn project_id_for(user_root: &Path, root: &Path) -> Result<String, WikiError> {
    let projects = listed_projects(user_root)?;
    if let Some(listed) = projects.projects.iter().find(|listed| listed.root == root) {
        return Ok(listed.id.clone());
    }
    let collections = if user_root.join(COLLECTION_REGISTRY_RELATIVE).is_file() {
        RagStore::open(user_root)?.load_registry_optional()?
    } else {
        None
    };
    let text = root.to_string_lossy();
    let free = |record: &&CollectionRecord| {
        record.kind == CollectionKind::RegisteredProject
            && !projects
                .projects
                .iter()
                .any(|listed| Some(&listed.id) == record.source_project_id.as_ref())
    };
    let records = || {
        collections
            .iter()
            .flat_map(|registry| &registry.collections)
            .filter(free)
    };
    let key = crate::store::locator_key(&text);
    let attached = records().find(|record| {
        let place = record
            .local_locator
            .as_deref()
            .map(crate::store::locator_key);
        place.as_deref() == Some(key.as_str())
    });
    let mark = folder_mark(&text);
    let last = || {
        records().find(|record| {
            record.local_locator.is_none()
                && ProjectLinks::of(record).folder.as_ref() == Some(&mark)
        })
    };
    if let Some(id) = attached
        .or_else(last)
        .and_then(|record| record.source_project_id.clone())
    {
        return Ok(id);
    }
    free_id(&projects, collections.as_ref(), root, |record| {
        ProjectLinks::of(record).elsewhere
    })
}

fn free_id(
    projects: &ProjectRegistry,
    collections: Option<&CollectionRegistry>,
    root: &Path,
    foreign: impl Fn(&CollectionRecord) -> bool,
) -> Result<String, WikiError> {
    for attempt in 0..64 {
        let id = path_id(root, attempt)?;
        let folder = derive_collection_id("directory", &id).unwrap_or_default();
        let used = projects.projects.iter().any(|project| project.id == id)
            || collections.is_some_and(|registry| {
                registry.collections.iter().any(|record| {
                    (record.source_project_id.as_deref() == Some(id.as_str())
                        || record.collection_id == folder)
                        && foreign(record)
                })
            });
        if !used {
            return Ok(id);
        }
    }
    Err(WikiError::Conflict(
        "no free project ID for this folder".to_owned(),
    ))
}

/// Move one claim into another collection. The containing page belongs to the old one.
pub(crate) fn moved_claim(
    claim: &CanonicalClaim,
    to: &str,
    renamed: &BTreeMap<String, String>,
) -> CanonicalClaim {
    let new_id = |id: &String| renamed.get(id).unwrap_or(id).clone();
    let mut claim = claim.clone();
    claim.claim_id = new_id(&claim.claim_id);
    to.clone_into(&mut claim.collection_id);
    claim.locator = claim_locator(to, &claim.claim_id);
    claim.document_id = None;
    claim.supersedes = claim.supersedes.iter().map(new_id).collect();
    claim.replacement = claim.replacement.as_ref().map(new_id);
    claim.digest = claim_digest(&claim);
    claim
}

/// The same current fact, recorded once on each computer.
pub(crate) fn same_fact(left: &CanonicalClaim, right: &CanonicalClaim) -> bool {
    !is_retired(left)
        && !is_retired(right)
        && left.claim_key == right.claim_key
        && left.normalized_fact == right.normalized_fact
        && (left.kind, left.status, left.visibility) == (right.kind, right.status, right.visibility)
        && left.subject == right.subject
        && left.lifetime == right.lifetime
        && left.scan_metadata == right.scan_metadata
        && left.observed_at == right.observed_at
        && left.verified_at == right.verified_at
}

/// Whether `ours` replaces the copy of the same claim that the target already has.
fn wins(ours: &CanonicalClaim, theirs: &CanonicalClaim) -> bool {
    if is_retired(theirs) {
        return false;
    }
    is_retired(ours) || ours.revision > theirs.revision
}

impl RagStore {
    /// Change the reserved aliases of collections. Returns whether anything changed.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid registry, a dirty store or a failed transaction.
    pub fn update_project_links(
        &self,
        edit: impl FnOnce(&mut CollectionRegistry),
    ) -> Result<bool, WikiError> {
        let _lock = CapabilityKnowledgeLock::acquire(self.root())?;
        self.reject_dirty_mutation()?;
        let Some(prior) = self.load_registry_optional()? else {
            return Ok(false);
        };
        let mut registry = prior.clone();
        edit(&mut registry);
        let registry = self.canonicalize_registry(&registry)?;
        if registry == prior {
            return Ok(false);
        }
        self.commit_canonical_writes_locked(vec![(
            PathBuf::from(COLLECTION_REGISTRY_RELATIVE),
            registry_bytes(&registry)?,
        )])?;
        Ok(true)
    }

    /// Make the folder of `from` a folder of the project `to` and move its knowledge there.
    ///
    /// Claims, both registries and the search index change in one transaction. A fact both
    /// sides recorded is kept once; different facts under one key are both kept. Claims in `both`
    /// belong to other computers that still use `from`: they stay there too, and those computers
    /// take them along when they follow.
    ///
    /// # Errors
    ///
    /// Returns an error for unknown or unsuitable collections, a dirty store or a failed
    /// transaction, which restores every file.
    pub fn join_project(
        &self,
        from: &str,
        to: &str,
        both: &BTreeSet<String>,
    ) -> Result<(), WikiError> {
        let _lock = CapabilityKnowledgeLock::acquire(self.root())?;
        self.reject_dirty_mutation()?;
        let mut change = Relocation::start(self, from)?;
        let said = change.said(from, to);
        let (mut old, mut new) = (change.links(from)?, change.links(to)?);
        if !matches!(said, Some((_, ProjectAnswer::Same))) {
            old.say(
                to,
                ProjectAnswer::Same,
                said.map_or(0, |(number, _)| number),
            );
        }
        // Two folders of this computer that meet in one collection are refused below.
        let first = old.from.take().unwrap_or_else(|| from.to_owned());
        new.from = Some(first).filter(|first| first != to);
        old.here = false;
        old.moved = true;
        change.set(from, &old)?;
        change.set(to, &new)?;
        change.take_folder(from, to, true)?;
        let claims =
            self.load_claims_for_collection(&change.registry, &BTreeSet::new(), Some(from))?;
        let (_, both) = with_their_history(&claims, &BTreeSet::new(), both);
        let writes = self.relocated_claims(&change.registry, from, to, &BTreeSet::new(), &both)?;
        change.commit(self, writes)
    }

    /// Give the folder of `from` a project of its own again. `from` stays for the project of the
    /// other computers. Returns the collection of the folder: the one it had before it joined, or
    /// a new one.
    ///
    /// Claims in `stay` remain in `from`, claims in `both` are copied, every other one moves.
    /// Claims that replaced each other are kept together.
    ///
    /// # Errors
    ///
    /// The same as [`Self::join_project`].
    pub fn separate_project(
        &self,
        from: &str,
        stay: &BTreeSet<String>,
        both: &BTreeSet<String>,
        projects: &CloudProjects,
    ) -> Result<String, WikiError> {
        let _lock = CapabilityKnowledgeLock::acquire(self.root())?;
        self.reject_dirty_mutation()?;
        let mut change = Relocation::start(self, from)?;
        let mut old = change.links(from)?;
        let to = change.own_place(from, old.from.as_deref())?;
        let mut new = change.links(&to)?;
        let partners = change.connected(from, &to);
        let everyone = change.registry.collections.clone();
        for other in &everyone {
            let id = &other.collection_id;
            if *id == to {
                continue;
            }
            let said = change.said(&to, id);
            let number = said.map_or(0, |(number, _)| number);
            if partners.contains(id) {
                new.say(id, ProjectAnswer::Different, number);
            } else if said.is_none()
                && matches!(
                    change.said(from, id),
                    Some((_, ProjectAnswer::Ask | ProjectAnswer::Different))
                )
            {
                // It was said about the shared project, so the address alone proves nothing.
                new.say(id, ProjectAnswer::Ask, number);
            }
        }
        if !projects.member.is_empty() {
            let times = projects.times_left(&old).saturating_add(1);
            old.left.insert(projects.member.clone(), times);
        }
        projects.sign(from, &mut old, false, true);
        old.here = false;
        old.moved = false;
        old.elsewhere = true;
        old.from = None;
        new.from = None;
        old.careful = true;
        change.set(from, &old)?;
        change.set(&to, &new)?;
        change.take_folder(from, &to, true)?;
        let claims =
            self.load_claims_for_collection(&change.registry, &BTreeSet::new(), Some(from))?;
        let (stay, both) = with_their_history(&claims, stay, both);
        let writes = self.relocated_claims(&change.registry, from, &to, &stay, &both)?;
        change.commit(self, writes)?;
        Ok(to)
    }

    /// Give what is here under `from` a collection of its own, because the cloud uses `from` for
    /// something else and no folder here can tell more. Claims in `stay`, which the cloud has
    /// too, remain. Returns the new collection.
    ///
    /// # Errors
    ///
    /// The same as [`Self::join_project`].
    pub fn set_project_aside(
        &self,
        from: &str,
        stay: &BTreeSet<String>,
    ) -> Result<String, WikiError> {
        let _lock = CapabilityKnowledgeLock::acquire(self.root())?;
        self.reject_dirty_mutation()?;
        let mut change = Relocation::start(self, from)?;
        let old = change.links(from)?;
        // What the other computers say is about their project, not about what moves.
        let new = ProjectLinks {
            here: old.here,
            elsewhere: old.elsewhere,
            careful: old.careful,
            cloud: old.cloud.clone(),
            ..ProjectLinks::default()
        };
        let to = change.own_place(from, None)?;
        change.set(&to, &new)?;
        let gone = ProjectLinks {
            elsewhere: true,
            cloud: old.cloud.clone(),
            ..ProjectLinks::default()
        };
        change.set(from, &gone)?;
        change.take_folder(from, &to, false)?;
        let none = BTreeSet::new();
        let writes = self.relocated_claims(&change.registry, from, &to, stay, &none)?;
        change.commit(self, writes)?;
        Ok(to)
    }

    /// How many current facts of `from` would move, stay and be copied by
    /// [`Self::separate_project`].
    ///
    /// # Errors
    ///
    /// Returns an error for an unreadable registry or claim.
    pub fn preview_separation(
        &self,
        from: &str,
        stay: &BTreeSet<String>,
        both: &BTreeSet<String>,
    ) -> Result<(usize, usize, usize), WikiError> {
        let claims = self.load_collection_claims(from)?;
        let (stay, both) = with_their_history(&claims, stay, both);
        let count = |wanted: &dyn Fn(&String) -> bool| {
            let current = claims.iter().filter(|claim| !is_retired(claim));
            current.filter(|claim| wanted(&claim.claim_id)).count()
        };
        Ok((
            count(&|id| !stay.contains(id) && !both.contains(id)),
            count(&|id| stay.contains(id)),
            count(&|id| both.contains(id)),
        ))
    }

    /// Keep one of the claims of `collection` that record the same current fact. They meet when
    /// two computers brought it here on different ways. Every computer keeps the same one.
    /// Returns the identifiers that went away, each with the one that stays.
    ///
    /// # Errors
    ///
    /// The same as [`Self::join_project`].
    pub fn merge_twin_claims(
        &self,
        collection: &str,
    ) -> Result<BTreeMap<String, String>, WikiError> {
        let _lock = CapabilityKnowledgeLock::acquire(self.root())?;
        self.reject_dirty_mutation()?;
        let gone = self.twin_claims(collection)?;
        if !gone.is_empty() {
            let writes = gone
                .keys()
                .map(|id| (PathBuf::from(claim_locator(collection, id)), Vec::new()))
                .collect();
            self.commit_canonical_writes_locked(writes)?;
        }
        Ok(gone)
    }

    /// What [`Self::merge_twin_claims`] would do.
    ///
    /// # Errors
    ///
    /// Returns an error for an unreadable registry or claim.
    pub fn twin_claims(&self, collection: &str) -> Result<BTreeMap<String, String>, WikiError> {
        let mut claims = self.load_collection_claims(collection)?;
        claims.sort_by(|left, right| left.claim_id.cmp(&right.claim_id));
        let mut gone = BTreeMap::new();
        for (at, claim) in claims.iter().enumerate() {
            if let Some(first) = claims[..at].iter().find(|known| same_fact(known, claim)) {
                gone.insert(claim.claim_id.clone(), first.claim_id.clone());
            }
        }
        Ok(gone)
    }

    /// Bring claims that landed in a collection whose project moved, for example from an older
    /// bundle, to the project. Returns whether anything changed.
    ///
    /// # Errors
    ///
    /// The same as [`Self::join_project`].
    pub fn follow_project(&self, from: &str, wanted: &BTreeSet<String>) -> Result<bool, WikiError> {
        let _lock = CapabilityKnowledgeLock::acquire(self.root())?;
        self.reject_dirty_mutation()?;
        let Some(registry) = self.load_registry_optional()? else {
            return Ok(false);
        };
        let Some(to) = goes_on_in(&registry, from).pop() else {
            return Ok(false);
        };
        let stay = self
            .load_claims_for_collection(&registry, &BTreeSet::new(), Some(from))?
            .into_iter()
            .map(|claim| claim.claim_id)
            .filter(|id| !wanted.contains(id))
            .collect();
        let writes = self.relocated_claims(&registry, from, &to, &stay, &BTreeSet::new())?;
        if writes.is_empty() {
            return Ok(false);
        }
        self.commit_canonical_writes_locked(writes)?;
        Ok(true)
    }

    /// The claim files of `from` as files of `to`, without those in `stay`. Those in `both` are
    /// copied. Every one gets the identifier that belongs to its new place: a claim is current in
    /// one collection only, and two computers can move it to different places at the same time.
    /// Empty bytes delete a file.
    fn relocated_claims(
        &self,
        registry: &CollectionRegistry,
        from: &str,
        to: &str,
        stay: &BTreeSet<String>,
        both: &BTreeSet<String>,
    ) -> Result<Vec<(PathBuf, Vec<u8>)>, WikiError> {
        let claims =
            |id: &str| self.load_claims_for_collection(registry, &BTreeSet::new(), Some(id));
        let (ours, theirs) = (claims(from)?, claims(to)?);
        let ours = ours
            .into_iter()
            .filter(|claim| !stay.contains(&claim.claim_id))
            .collect::<Vec<_>>();
        let twins = ours
            .iter()
            .filter_map(|claim| {
                let twin = theirs
                    .iter()
                    .find(|known| known.claim_id != claim.claim_id && same_fact(known, claim))?;
                Some((claim.claim_id.clone(), twin.claim_id.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        let mut renamed = twins.clone();
        for claim in &ours {
            renamed
                .entry(claim.claim_id.clone())
                .or_insert_with(|| claim_id_in(to, &claim.claim_id));
        }
        let mut writes = Vec::new();
        for claim in &ours {
            if !both.contains(&claim.claim_id) {
                writes.push((
                    PathBuf::from(claim_locator(from, &claim.claim_id)),
                    Vec::new(),
                ));
            }
            if twins.contains_key(&claim.claim_id) {
                continue;
            }
            let moved = moved_claim(claim, to, &renamed);
            let known = theirs.iter().find(|known| known.claim_id == moved.claim_id);
            if known.is_none_or(|known| wins(&moved, known)) {
                let text = render_claim_markdown(&moved).map_err(rag_error)?;
                writes.push((PathBuf::from(&moved.locator), text.into_bytes()));
            }
        }
        Ok(writes)
    }
}

/// The identifier a claim gets when it goes on in the collection `to`. Every computer finds the
/// same one.
#[must_use]
pub fn claim_id_in(to: &str, claim_id: &str) -> String {
    let digest = sha256_digest(format!("hive-moved-claim\0{to}\0{claim_id}").as_bytes());
    format!("claim-{}", &digest["sha256:".len()..])
}

/// Claims that replaced each other have one history. When its parts would go to different
/// places, both places get all of it.
fn with_their_history(
    claims: &[CanonicalClaim],
    stay: &BTreeSet<String>,
    both: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut stay, mut both) = (stay.clone(), both.clone());
    loop {
        let before = both.len();
        for claim in claims {
            for other in claim.supersedes.iter().chain(&claim.replacement) {
                if !claims.iter().any(|known| known.claim_id == *other) {
                    continue;
                }
                let place = |id: &String| (stay.contains(id), both.contains(id));
                if place(&claim.claim_id) != place(other) {
                    for id in [&claim.claim_id, other] {
                        stay.remove(id);
                        both.insert(id.clone());
                    }
                }
            }
        }
        if both.len() == before {
            return (stay, both);
        }
    }
}

/// One folder that gets another collection: both registries, changed in memory first.
struct Relocation {
    registry: CollectionRegistry,
    projects: ProjectRegistry,
    listed: bool,
}

impl Relocation {
    fn start(store: &RagStore, from: &str) -> Result<Self, WikiError> {
        let registry = store
            .load_registry_optional()?
            .ok_or_else(|| WikiError::Conflict("there is no collection registry".to_owned()))?;
        let change = Self {
            registry,
            projects: listed_projects(store.root_path())?,
            listed: false,
        };
        let kind = change.find(from)?.kind;
        if !matches!(
            kind,
            CollectionKind::RegisteredProject | CollectionKind::Directory
        ) {
            return Err(unsuitable());
        }
        Ok(change)
    }

    fn find(&self, id: &str) -> Result<&CollectionRecord, WikiError> {
        self.registry
            .collections
            .iter()
            .find(|record| record.collection_id == id)
            .ok_or_else(|| WikiError::InvalidInput(format!("unknown collection `{id}`")))
    }

    fn links(&self, id: &str) -> Result<ProjectLinks, WikiError> {
        self.find(id).map(ProjectLinks::of)
    }

    fn change(&mut self, id: &str) -> Result<&mut CollectionRecord, WikiError> {
        self.registry
            .collections
            .iter_mut()
            .find(|record| record.collection_id == id)
            .ok_or_else(|| WikiError::InvalidInput(format!("unknown collection `{id}`")))
    }

    fn set(&mut self, id: &str, links: &ProjectLinks) -> Result<(), WikiError> {
        links.write(self.change(id)?);
        Ok(())
    }

    fn said(&self, left: &str, right: &str) -> Option<(u32, ProjectAnswer)> {
        stated(self.find(left).ok()?, self.find(right).ok()?)
    }

    /// `from` and everything that statements connect with it, without going through `own`.
    fn connected(&self, from: &str, own: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::from([from.to_owned()]);
        loop {
            let more = self
                .registry
                .collections
                .iter()
                .map(|record| &record.collection_id)
                .filter(|id| *id != own && !found.contains(*id))
                .filter(|id| {
                    found
                        .iter()
                        .any(|known| matches!(self.said(known, id), Some((_, ProjectAnswer::Same))))
                })
                .cloned()
                .collect::<Vec<_>>();
            if more.is_empty() {
                return found;
            }
            found.extend(more);
        }
    }

    /// The collection the folder had before, or a new one.
    fn own_place(&mut self, from: &str, before: Option<&str>) -> Result<String, WikiError> {
        let old = self.find(from)?.clone();
        if let Some(known) = before.and_then(|id| self.find(id).ok()) {
            if known.kind == old.kind && known.local_locator.is_none() {
                return Ok(known.collection_id.clone());
            }
        }
        let listed = self
            .projects
            .projects
            .iter()
            .find(|project| Some(&project.id) == old.source_project_id.as_ref())
            .map(|project| project.root.clone());
        let place = old.local_locator.as_ref().map(PathBuf::from).or(listed);
        let place = place.unwrap_or_else(|| PathBuf::from(from));
        let id = free_id(&self.projects, Some(&self.registry), &place, |_| true)?;
        let registered = old.kind == CollectionKind::RegisteredProject;
        let namespace = if registered { "project" } else { "directory" };
        let record = CollectionRecord {
            collection_id: derive_collection_id(namespace, &id)
                .map_err(|error| WikiError::InvalidInput(error.to_string()))?,
            state: CollectionState::Detached,
            aliases: if registered {
                vec![id.clone()]
            } else {
                Vec::new()
            },
            local_locator: None,
            source_project_id: registered.then_some(id),
            explicitly_detached: false,
            extra_locators: Vec::new(),
            ..old
        };
        let new = record.collection_id.clone();
        self.registry.collections.push(record);
        Ok(new)
    }

    /// `to` becomes the collection of the folder of `from`, with its names and copies. Without
    /// `needed`, a folder that is away now is no error.
    fn take_folder(&mut self, from: &str, to: &str, needed: bool) -> Result<(), WikiError> {
        let mut old = self.find(from)?.clone();
        let mut new = self.find(to)?.clone();
        let folder = old
            .local_locator
            .clone()
            .or_else(|| new.local_locator.clone());
        if old.collection_id == new.collection_id
            || old.kind != new.kind
            || (needed && folder.is_none())
            || (new.local_locator.is_some() && new.local_locator != folder)
        {
            return Err(unsuitable());
        }
        if old.kind == CollectionKind::RegisteredProject {
            let entry = self
                .projects
                .projects
                .iter_mut()
                .find(|project| Some(&project.id) == old.source_project_id.as_ref());
            if let (Some(entry), Some(id)) = (entry, &new.source_project_id) {
                entry.id.clone_from(id);
                self.listed = true;
            } else if needed {
                return Err(WikiError::Conflict(
                    "the project is not registered".to_owned(),
                ));
            }
        }
        let (mut old_links, mut new_links) = (ProjectLinks::of(&old), ProjectLinks::of(&new));
        old_links.folder = None;
        // This is about the folder, not about a project.
        new_links.careful = std::mem::take(&mut old_links.careful);
        if needed {
            new_links.here = true;
            new_links.elsewhere = false;
        }
        new_links.moved = false;
        // The place can be new; what is said about it from now on is about the same cloud.
        new_links.cloud = new_links.cloud.or_else(|| old_links.cloud.clone());
        if let Some(folder) = &folder {
            new_links.folder = Some(folder_mark(folder));
        }
        let own_id = old.source_project_id.clone();
        let (kept, names): (Vec<_>, Vec<_>) = std::mem::take(&mut old.aliases)
            .into_iter()
            .partition(|alias| is_link_alias(alias) || Some(alias) == own_id.as_ref());
        old.aliases = kept;
        new.aliases.extend(names);
        old_links.write(&mut old);
        new_links.write(&mut new);
        new.extra_locators.append(&mut old.extra_locators);
        new.extra_locators
            .retain(|extra| Some(extra) != folder.as_ref());
        new.state = if folder.is_some() {
            CollectionState::Attached
        } else {
            CollectionState::Detached
        };
        new.local_locator = folder;
        new.explicitly_detached = old.explicitly_detached && !needed;
        new.default_visibility = old.default_visibility;
        old.local_locator = None;
        old.state = CollectionState::Detached;
        old.explicitly_detached &= needed;
        *self.change(from)? = old;
        *self.change(to)? = new;
        Ok(())
    }

    fn commit(
        mut self,
        store: &RagStore,
        mut writes: Vec<(PathBuf, Vec<u8>)>,
    ) -> Result<(), WikiError> {
        if self.listed {
            self.projects.projects.sort_by(|a, b| a.id.cmp(&b.id));
            let bytes = serde_yaml::to_string(&self.projects)
                .map_err(|error| WikiError::Io(format!("cannot write projects: {error}")))?
                .into_bytes();
            crate::shared::validate_project_registry_bytes(store.root_path(), &bytes)?;
            writes.push((PathBuf::from(PROJECT_REGISTRY_RELATIVE), bytes));
        }
        let registry = store.canonicalize_registry(&self.registry)?;
        RagStore::validate_unique_locators(&registry)?;
        writes.push((
            PathBuf::from(COLLECTION_REGISTRY_RELATIVE),
            registry_bytes(&registry)?,
        ));
        store.commit_canonical_writes_locked(writes)?;
        Ok(())
    }
}

fn unsuitable() -> WikiError {
    WikiError::Conflict("these two collections cannot become one project".to_owned())
}

#[cfg(test)]
mod tests;
