//! Connect a project here with the same project of another computer (OV170-411, ADR-0036).
//!
//! `prepare` runs before the comparison and notes what identifies the folders here. `connect`
//! runs after it, when the projects of the other computers are known, and moves a project into
//! the collection all computers share. That happens without asking only for the same repository
//! address with the same first commit. Anything weaker is a question, and until its answer the
//! knowledge of both stays apart.

use super::job::{Job, Stop};
use super::project_identity::evidence;
use super::record::{cloud_mark, Origin, ProjectNotes};
use super::sync_run::{back_up, project_claim, SyncReport};
use crate::user_setup::{CloudWikiPreferences, InterfaceLanguage};
use hive_core::sha256_digest;
use hive_wiki::bundle_store::cloud_apply::cloud_claim_paths;
use hive_wiki::bundle_store::cloud_questions::{
    CloudAnswer, CloudQuestion, CloudQuestionKind, CloudQuestionSide,
};
use hive_wiki::cloud_sync::CloudState;
use hive_wiki::collection::{
    CollectionKind, CollectionRecord, CollectionRegistry, CollectionState,
};
use hive_wiki::project_link::{
    claim_id_in, enter_cloud, listed_projects, trust, CloudProjects, ConfirmedProject,
    ProjectAnswer, ProjectEvidence, ProjectIndex, ProjectLinks, ProjectRelation,
};
use hive_wiki::rag::{is_retired, RagVisibility};
use hive_wiki::shared::{usable_registered_root, ProjectRegistry};
use hive_wiki::store::{RagStore, COLLECTION_REGISTRY_RELATIVE};
use hive_wiki::WikiError;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Facts shown so the user can recognize the project of the other computer.
const SHOWN_FACTS: usize = 3;
const QUESTION: &str = "project-";

fn store(user_root: &Path) -> Result<Option<RagStore>, WikiError> {
    if !crate::project_catalog::catalog_ready(user_root)
        || !user_root.join(COLLECTION_REGISTRY_RELATIVE).is_file()
    {
        return Ok(None);
    }
    RagStore::open(user_root).map(Some)
}

fn is_project(record: &CollectionRecord) -> bool {
    matches!(
        record.kind,
        CollectionKind::RegisteredProject | CollectionKind::Directory
    )
}

/// The usable folder of a project that is attached here.
fn folder(record: &CollectionRecord) -> Option<PathBuf> {
    let locator = record.local_locator.as_deref().map(Path::new)?;
    (is_project(record) && record.state == CollectionState::Attached)
        .then(|| usable_registered_root(locator))?
}

/// What the comparison has to know about this computer.
pub(super) struct Here {
    pub(super) projects: CloudProjects,
    notes: ProjectNotes,
}

impl Here {
    /// The name of this computer in the collection records follows from its random identifier.
    fn read(job: &Job<'_>, cloud: Option<&CloudWikiPreferences>) -> Self {
        let notes = job.records.projects();
        let projects = CloudProjects {
            cloud: cloud.map_or_else(String::new, cloud_mark),
            member: notes.member.clone(),
            earlier: notes.earlier.clone(),
            evidence: BTreeMap::new(),
            seen: cloud.map_or_else(BTreeMap::new, |cloud| notes.seen(cloud)),
            confirmed: cloud.map_or_else(BTreeMap::new, |cloud| notes.confirmed(cloud)),
            merged: BTreeSet::new(),
        };
        Self { projects, notes }
    }

    fn rename(&mut self, computer_id: &str) {
        let member = member_name(computer_id);
        if self.notes.member != member {
            let before = std::mem::replace(&mut self.notes.member, member.clone());
            if !before.is_empty() {
                self.notes.earlier.insert(before);
            }
            self.notes.earlier.remove(&member);
        }
        self.projects.member = member;
        self.projects.earlier.clone_from(&self.notes.earlier);
    }

    /// Read what identifies the folders here. A second clone on this computer keeps its own
    /// knowledge, so only one of the clones can stand for the project on other computers.
    fn look(&mut self, registry: &CollectionRegistry, state: &CloudState) {
        let known = |id: &String| {
            let item = state.records.get(id)?;
            let record: CloudRecord = serde_json::from_str(&item.content).ok()?;
            self.projects.entry(&record.aliases)
        };
        let mut taken = BTreeSet::new();
        let mut found = Vec::new();
        for record in registry.collections.iter().filter(|one| is_project(one)) {
            let id = &record.collection_id;
            // A careful folder says no address in the cloud, so what it was is noted here.
            let careful = ProjectLinks::of(record).careful;
            let seen = self.projects.seen.get(id).filter(|_| careful);
            let entry = seen.cloned().or_else(|| known(id));
            let now = folder(record).and_then(|folder| evidence(&folder));
            let stays = match (&entry, &now) {
                (Some(entry), Some(now)) => !entry.keys.is_disjoint(&now.keys),
                _ => false,
            };
            // It connects with nobody by itself, so another clone here can stand for the project.
            if !careful && (stays || now.is_none()) {
                // Also a folder that is away now, such as one on a drive that is not connected.
                taken.extend(entry.into_iter().flat_map(|entry| entry.keys));
            }
            if let Some(now) = now {
                found.push((id.clone(), now, stays, careful));
            }
        }
        found.sort_by_key(|(_, _, stays, _)| !stays);
        for (id, now, stays, careful) in found {
            let free = careful || stays || now.keys.is_disjoint(&taken);
            if !careful {
                taken.extend(now.keys.iter().cloned());
            }
            let now = if free {
                now
            } else {
                ProjectEvidence::default()
            };
            self.projects.evidence.insert(id, now);
        }
    }

    /// The folder of `id` belongs to this collection of this cloud, whatever comes next.
    fn confirm(&mut self, cloud: &CloudWikiPreferences, id: &str, links: &ProjectLinks) {
        let Some(now) = self.projects.evidence.get(id) else {
            return;
        };
        let answer = ConfirmedProject {
            evidence: now.digest(),
            after: self.projects.times_left(links),
        };
        self.projects
            .confirmed
            .insert(id.to_owned(), answer.clone());
        self.notes.confirm(cloud, id, Some(answer));
    }

    fn doubt(&mut self, cloud: &CloudWikiPreferences, id: &str) {
        self.projects.confirmed.remove(id);
        self.notes.confirm(cloud, id, None);
    }

    /// `Records::save_state` writes the same file, so only these parts are replaced.
    fn save(&self, job: &Job<'_>, cloud: Option<&CloudWikiPreferences>) -> Result<(), WikiError> {
        let mut notes = job.records.projects();
        notes.member.clone_from(&self.notes.member);
        notes.earlier.clone_from(&self.notes.earlier);
        notes.links.clone_from(&self.notes.links);
        if let Some(cloud) = cloud {
            let before = notes.confirmed(cloud);
            for id in before.keys().chain(self.projects.confirmed.keys()) {
                notes.confirm(cloud, id, self.projects.confirmed.get(id).cloned());
            }
            if self.projects.seen != notes.seen(cloud) {
                notes.see(cloud, &self.projects.seen);
            }
        }
        if notes != job.records.projects() {
            job.records.save_projects(&notes)?;
        }
        Ok(())
    }

    /// Remember what careful folders are while they belong to their projects.
    pub(super) fn note_seen(
        &mut self,
        job: &Job<'_>,
        cloud: &CloudWikiPreferences,
        state: &CloudState,
    ) -> Result<(), WikiError> {
        let Some(store) = store(job.user_root)? else {
            return Ok(());
        };
        for record in &store.load_registry()?.collections {
            let id = &record.collection_id;
            let links = ProjectLinks::of(record);
            let now = self.projects.evidence.get(id);
            if let Some(now) = now.filter(|_| links.careful && !state.divergent.contains(id)) {
                self.projects.seen.insert(id.clone(), now.clone());
            }
        }
        self.save(job, Some(cloud))
    }

    /// Keep one copy of a fact that reached a project here on two ways. Returns whether one went
    /// away, so the comparison has to run again.
    pub(super) fn merge_twins(
        &mut self,
        job: &Job<'_>,
        received: &[String],
    ) -> Result<bool, WikiError> {
        let mut arrived = received
            .iter()
            .filter_map(|path| Some(project_claim(path)?.0))
            .collect::<BTreeSet<_>>();
        let Some(store) = store(job.user_root)?.filter(|_| !arrived.is_empty()) else {
            return Ok(false);
        };
        let registry = store.load_registry()?;
        arrived.retain(|id| {
            let mut records = registry.collections.iter();
            records.any(|record| record.collection_id == **id && folder(record).is_some())
        });
        let mut changed = false;
        for collection in arrived {
            let twins = store.twin_claims(collection)?;
            if twins.is_empty() {
                continue;
            }
            // First, so the one that stays never counts as recorded by one side alone.
            let origins = job.records.origins(&self.projects.cloud);
            let differ = |(old, kept): &(&String, &String)| origins.of(old) != origins.of(kept);
            let both = twins.iter().filter(differ);
            let both = both.map(|(_, kept)| kept.clone()).collect();
            job.records.doubt_origins(&self.projects.cloud, &both)?;
            let gone = store.merge_twin_claims(collection)?;
            changed |= !gone.is_empty();
            self.projects.merged.extend(gone.into_keys());
        }
        Ok(changed)
    }
}

/// The name of a computer in the collection records. It tells nothing about the computer.
fn member_name(computer_id: &str) -> String {
    let digest = sha256_digest(format!("hive-project-member\0{computer_id}").as_bytes());
    digest["sha256:".len()..][..16].to_owned()
}

/// The part of a cloud record that is needed here.
#[derive(Deserialize)]
struct CloudRecord {
    #[serde(default)]
    aliases: Vec<String>,
}

fn claim_ids(store: &RagStore, collection: &str) -> Result<BTreeSet<String>, WikiError> {
    let claims = store.load_collection_claims(collection)?;
    Ok(claims.into_iter().map(|claim| claim.claim_id).collect())
}

/// Note what identifies every project here, and which collections belong to other computers.
pub(super) fn prepare(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    computer_id: &str,
    state: &CloudState,
) -> Result<Here, WikiError> {
    let mut here = Here::read(job, Some(cloud));
    here.rename(computer_id);
    let Some(store) = store(job.user_root)? else {
        here.save(job, Some(cloud))?;
        return Ok(here);
    };
    let mark = here.projects.cloud.clone();
    let mut registry = store.load_registry()?;
    let before = registry.clone();
    enter_cloud(&mut registry, &mark, &mut here.notes.links);
    if registry != before {
        // Saved first: the marks of the other cloud must not get lost in between.
        here.save(job, Some(cloud))?;
        let mut saved = here.notes.links.clone();
        store.update_project_links(|registry| enter_cloud(registry, &mark, &mut saved))?;
    }
    let projects = listed_projects(job.user_root)?;
    let mut marks = BTreeMap::new();
    for record in registry.collections.iter().filter(|one| is_project(one)) {
        let before = ProjectLinks::of(record);
        let mut links = before.clone();
        let id = &record.collection_id;
        if folder(record).is_some() {
            links.here = true;
            links.elsewhere = false;
            links.moved = false;
            if let Some(locator) = &record.local_locator {
                links.remember_folder(locator);
            }
        } else if !links.here && !links.moved && belongs_elsewhere(record, &projects) {
            links.elsewhere = true;
        }
        if links != before {
            marks.insert(id.clone(), links);
        }
    }
    if !marks.is_empty() {
        store.update_project_links(|registry| {
            for record in &mut registry.collections {
                if let Some(links) = marks.get(&record.collection_id) {
                    links.write(record);
                }
            }
        })?;
    }
    here.look(&registry, state);
    here.save(job, Some(cloud))?;
    Ok(here)
}

/// An older Hive did not mark what arrived from another computer. No folder here owns it.
fn belongs_elsewhere(record: &CollectionRecord, projects: &ProjectRegistry) -> bool {
    record.local_locator.is_none()
        && !record.explicitly_detached
        && projects
            .projects
            .iter()
            .all(|project| Some(&project.id) != record.source_project_id.as_ref())
}

/// What `connect` and the questions look at.
struct Overview {
    registry: CollectionRegistry,
    /// Projects here by collection, with their folder.
    here: BTreeMap<String, PathBuf>,
}

impl Overview {
    fn read(store: &RagStore) -> Result<Self, WikiError> {
        let registry = store.load_registry()?;
        let here = registry
            .collections
            .iter()
            .filter_map(|record| Some((record.collection_id.clone(), folder(record)?)))
            .collect();
        Ok(Self { registry, here })
    }

    fn find(&self, id: &str) -> Option<&CollectionRecord> {
        let mut records = self.registry.collections.iter();
        records.find(|record| record.collection_id == id)
    }
}

/// The projects of a registry, and which of them a project here can be compared with.
struct Projects<'a> {
    index: ProjectIndex<'a>,
    /// Projects of other computers that the cloud has. Other projects of this computer never
    /// take part.
    foreign: Vec<bool>,
}

impl<'a> Projects<'a> {
    fn new(registry: &'a CollectionRegistry, state: &CloudState) -> Self {
        let index = ProjectIndex::new(&registry.collections);
        let foreign = index.places().map(|at| {
            let (record, links) = (index.record(at), index.links(at));
            let id = &record.collection_id;
            state.collections.contains(id)
                && !state.divergent.contains(id)
                && !record.explicitly_detached
                // A moved one carries what was said about it.
                && (links.elsewhere || links.moved)
        });
        Self {
            foreign: foreign.collect(),
            index,
        }
    }

    fn id(&self, at: usize) -> &'a str {
        &self.index.record(at).collection_id
    }

    /// The collection every computer uses for this project: the first one of those in the
    /// cloud that some computer still uses, so all pick the same without talking to each other.
    fn target(&self, state: &CloudState, own: &str) -> Option<&'a str> {
        let own = self.index.find(own)?;
        self.index
            .same_project(own, &|at| self.foreign[at])
            .into_iter()
            .filter(|at| {
                state.collections.contains(self.id(*at))
                    && (*at == own || !self.index.links(*at).members.is_empty())
            })
            .map(|at| self.id(at))
            .min()
    }

    /// Projects of other computers that could be the one here, one of each group.
    fn unsure(&self, own: &str) -> Vec<&'a str> {
        let Some(own) = self.index.find(own) else {
            return Vec::new();
        };
        let mine = self.index.same_project(own, &|at| self.foreign[at]);
        let other = |at: usize| self.foreign[at] && !mine.contains(&at);
        let near = mine.iter().flat_map(|one| self.index.related(*one));
        let near = near.filter(|at| other(*at)).collect::<BTreeSet<_>>();
        let mut seen = BTreeSet::new();
        let mut found = Vec::new();
        for at in near {
            if seen.contains(&at) {
                continue;
            }
            // Several collections can already be one project; one question covers them.
            let group = self.index.same_project(at, &other);
            seen.extend(group.iter().copied());
            let pairs = || {
                mine.iter()
                    .flat_map(|one| group.iter().map(move |other| (*one, *other)))
            };
            if pairs().any(|(one, other)| self.index.refused(one, other)) {
                continue;
            }
            // Equal evidence that did not connect them fits more than one project.
            let related = pairs().filter(|(one, other)| {
                self.index.relation(*one, *other) != ProjectRelation::Different
            });
            found.extend(related.map(|(_, other)| self.id(other)).min());
        }
        found
    }
}

/// Move every project here that is certainly a project of another computer. Returns whether
/// something moved, so the comparison has to run again.
pub(super) fn connect(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    state: &mut CloudState,
    here: &mut Here,
    report: &mut SyncReport,
) -> Result<bool, Stop> {
    let Some(store) = store(job.user_root)? else {
        return Ok(false);
    };
    let mut changed = set_aside(job, &store, state, here)?;
    changed |= follow(&store, state)?;
    let mut moves = mapped(job, &store.load_registry()?)?;
    let by_hand = moves.clone();
    let overview = Overview::read(&store)?;
    let known = Projects::new(&overview.registry, state);
    for id in overview.here.keys() {
        if state.divergent.contains(id) {
            continue;
        }
        if let Some(target) = known.target(state, id).filter(|target| target != id) {
            let taken = overview.here.contains_key(target)
                || moves.iter().any(|(from, to)| from == id || to == target);
            if !taken {
                moves.push((id.clone(), target.to_owned()));
            }
        }
    }
    let mut names = Vec::new();
    for (from, to) in &moves {
        let place = overview.here.get(from).or_else(|| overview.here.get(to));
        let place = place.cloned().unwrap_or_default();
        keep_copy(job, from, report)?;
        if let Err(error) = join(job, &store, here, from, to) {
            if error.is_lock_timeout() {
                return Err(error.into());
            }
            // Nothing changed for this project; everything else still syncs.
            let text = job.say(
                "다른 컴퓨터의 같은 프로젝트와 연결하지 못했습니다. 이 컴퓨터의 지식은 그대로입니다.",
                "Hive could not connect a project with the same one of your other computer. The knowledge here is unchanged.",
            );
            let text = format!("{text} ({}: {error})", short_name(&place));
            report
                .problems
                .push(("hive.cloud-project-not-connected", text.clone()));
            report.notices.push(text);
            continue;
        }
        here.doubt(cloud, from);
        if by_hand.contains(&(from.clone(), to.clone())) {
            store.update_project_links(|registry| trust(registry, to))?;
        }
        // A project mapped by hand was read under the collection the user chose.
        let read = here.projects.evidence.remove(from);
        if let Some(read) = here.projects.evidence.get(to).cloned().or(read) {
            here.projects.evidence.insert(to.clone(), read);
        }
        let links = overview
            .find(to)
            .map_or_else(ProjectLinks::default, ProjectLinks::of);
        here.confirm(cloud, to, &links);
        here.save(job, Some(cloud))?;
        crate::project_catalog::after_project_change(job.user_root, &place);
        names.push(short_name(&place));
    }
    if !names.is_empty() {
        let names = names.join(", ");
        let text = if job.language == InterfaceLanguage::Ko {
            format!("다른 컴퓨터의 같은 프로젝트와 연결해 지식을 함께 씁니다: {names}")
        } else {
            format!("Connected with the same project of your other computer, so both share its knowledge: {names}")
        };
        report
            .problems
            .push(("hive.cloud-project-connected", text.clone()));
        report.notices.push(text);
        changed = true;
    }
    here.save(job, Some(cloud))?;
    Ok(changed)
}

/// Move the folder of `from` and its facts. What proves the origin of a fact goes along.
fn join(
    job: &Job<'_>,
    store: &RagStore,
    here: &mut Here,
    from: &str,
    to: &str,
) -> Result<(), WikiError> {
    let cloud = &here.projects.cloud;
    let origins = job.records.origins(cloud);
    let ours = claim_ids(store, from)?;
    let theirs = claim_ids(store, to)?;
    // Only what was recorded here leaves the old collection. Another computer can still use it for
    // everything else, also when its folder is in doubt now and the cloud does not name it.
    let mut both = ours.clone();
    both.retain(|id| origins.of(id) != Some(Origin::Here));
    let words = |collection: &str| {
        let claims = store.load_collection_claims(collection)?;
        let current = claims.into_iter().filter(|claim| !is_retired(claim));
        Ok::<_, WikiError>(
            current
                .map(|claim| ((claim.claim_key, claim.normalized_fact), claim.claim_id))
                .collect::<BTreeMap<_, _>>(),
        )
    };
    let (mine, other) = (words(from)?, words(to)?);
    let renamed = ours
        .iter()
        .map(|id| (id.clone(), claim_id_in(to, id)))
        .collect::<BTreeMap<_, _>>();
    // Facts both recorded are kept once, under the name the shared project has for them.
    let twins = mine
        .iter()
        .filter_map(|(fact, id)| Some((id, other.get(fact)?)))
        .collect::<Vec<_>>();
    let shared = twins
        .iter()
        .filter(|(id, kept)| origins.of(id) != origins.of(kept))
        .map(|(_, kept)| (*kept).clone())
        .chain(renamed.values().filter(|id| theirs.contains(*id)).cloned())
        .collect();
    job.records.carry_origins(cloud, &renamed)?;
    job.records.doubt_origins(cloud, &shared)?;
    store.join_project(from, to, &both)?;
    let merged = twins.into_iter().map(|(id, _)| id.clone());
    here.projects.merged.extend(merged);
    Ok(())
}

/// Whether the cloud had this claim when both sides last agreed.
fn in_cloud(state: &CloudState, collection: &str, claim: &str) -> bool {
    let path = format!(".hive/portable/collections/{collection}/Claims/{claim}.md");
    let base = state.base.get(&path);
    base.is_some_and(|base| base.sha256.is_some())
}

/// Collections the cloud uses for something else, without a folder here that could tell more:
/// what is here gets a name of its own, and the cloud's project can come.
fn set_aside(
    job: &Job<'_>,
    store: &RagStore,
    state: &mut CloudState,
    here: &Here,
) -> Result<bool, WikiError> {
    let registry = store.load_registry()?;
    let mut changed = false;
    for record in registry.collections.iter().filter(|one| is_project(one)) {
        let id = &record.collection_id;
        if !state.divergent.contains(id) || folder(record).is_some() {
            continue;
        }
        // What the cloud has under this name stays there for the computers that use it.
        let mut stay = claim_ids(store, id)?;
        let mut moves = stay.clone();
        stay.retain(|claim| in_cloud(state, id, claim));
        moves.retain(|claim| !stay.contains(claim));
        let new = store.set_project_aside(id, &stay)?;
        let renamed = moves.into_iter().map(|claim| {
            let there = claim_id_in(&new, &claim);
            (claim, there)
        });
        let cloud = &here.projects.cloud;
        job.records.carry_origins(cloud, &renamed.collect())?;
        state.divergent.remove(id);
        changed = true;
    }
    Ok(changed)
}

/// Facts that landed under the old name of a project that moved, such as those of an older
/// bundle, follow it. What the cloud has under that name belongs to the computers still there.
fn follow(store: &RagStore, state: &CloudState) -> Result<bool, WikiError> {
    let registry = store.load_registry()?;
    let mut changed = false;
    for record in registry
        .collections
        .iter()
        .filter(|record| ProjectLinks::of(record).moved)
    {
        let id = &record.collection_id;
        let mut only_here = claim_ids(store, id)?;
        only_here.retain(|claim| !in_cloud(state, id, claim));
        if !only_here.is_empty() {
            changed |= store.follow_project(id, &only_here)?;
        }
    }
    Ok(changed)
}

/// Folders the user already mapped by hand to a collection of another computer
/// (`collection detach`, then `map`). That answer is kept.
fn mapped(
    job: &Job<'_>,
    registry: &CollectionRegistry,
) -> Result<Vec<(String, String)>, WikiError> {
    let projects = listed_projects(job.user_root)?;
    let mut moves = Vec::new();
    for project in projects.projects.iter().filter(|project| project.enabled) {
        let own = registry.collections.iter().find(|record| {
            record.kind == CollectionKind::RegisteredProject
                && record.source_project_id.as_ref() == Some(&project.id)
                && record.explicitly_detached
        });
        let chosen = registry.collections.iter().find(|record| {
            record.kind == CollectionKind::RegisteredProject
                && projects
                    .projects
                    .iter()
                    .all(|listed| Some(&listed.id) != record.source_project_id.as_ref())
                && folder(record).is_some_and(|folder| folder == project.root)
        });
        if let (Some(own), Some(chosen)) = (own, chosen) {
            moves.push((own.collection_id.clone(), chosen.collection_id.clone()));
        }
    }
    Ok(moves)
}

/// Copy the registries and the claims before they change.
fn keep_copy(job: &Job<'_>, collection: &str, report: &mut SyncReport) -> Result<(), Stop> {
    let copy =
        crate::user_install::backup::before_project_join(job.user_root).map_err(WikiError::Io)?;
    report
        .backups
        .extend(copy.map(|path| crate::run::portable_relative_path(&path)));
    let claims = cloud_claim_paths(job.user_root, collection)?;
    if !claims.is_empty() {
        report.backups.push(back_up(job, &claims)?);
    }
    Ok(())
}

fn short_name(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// One open question: a project here and a collection of another computer.
struct Open {
    own: String,
    other: String,
    folder: PathBuf,
}

impl Open {
    fn id(&self) -> String {
        let digest = sha256_digest(format!("{}\0{}", self.own, self.other).as_bytes());
        format!("{QUESTION}{}", &digest["sha256:".len()..][..16])
    }
}

fn open(overview: &Overview, state: &CloudState) -> Vec<Open> {
    let known = Projects::new(&overview.registry, state);
    let mut open = Vec::new();
    for (id, folder) in &overview.here {
        let others = if !state.divergent.contains(id) {
            known.unsure(id)
        } else if state.records.contains_key(id) {
            // The same ID, but nothing proves the same project any more.
            vec![id.as_str()]
        } else {
            Vec::new()
        };
        open.extend(others.into_iter().map(|other| Open {
            own: id.clone(),
            other: other.to_owned(),
            folder: folder.clone(),
        }));
    }
    open
}

/// The collections of the first open question, for tests.
#[cfg(test)]
pub(super) fn first_open(user_root: &Path, state: &CloudState) -> Option<(String, String)> {
    let overview = Overview::read(&store(user_root).ok()??).ok()?;
    let first = open(&overview, state).into_iter().next()?;
    Some((first.own, first.other))
}

/// The questions whether two projects are the same.
pub(super) fn waiting(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
) -> Result<Vec<CloudQuestion>, WikiError> {
    let Some(store) = store(job.user_root)? else {
        return Ok(Vec::new());
    };
    let state = job.records.state(cloud);
    let overview = Overview::read(&store)?;
    open(&overview, &state)
        .into_iter()
        .map(|asked| {
            // Facts of the other computer are not here while the same ID is in doubt.
            let same_name = asked.own == asked.other;
            let theirs = if same_name {
                other_computers(job, cloud, &state, &asked.own)
            } else {
                sample(job, &store, &asked.other, None)?
            };
            Ok(CloudQuestion {
                id: asked.id(),
                kind: if same_name {
                    CloudQuestionKind::SameName
                } else {
                    CloudQuestionKind::SameProject
                },
                name: short_name(&asked.folder),
                here: side(format!(
                    "{}{} · {}",
                    asked.folder.display(),
                    careful_note(job, overview.find(&asked.own)),
                    sample(job, &store, &asked.own, Some(&cloud_mark(cloud)))?
                )),
                cloud: side(theirs),
                answers: vec![CloudAnswer::Cloud, CloudAnswer::ThisComputer],
                paths: Vec::new(),
            })
        })
        .collect()
}

/// Why Hive asks although the address can be the same.
fn careful_note(job: &Job<'_>, own: Option<&CollectionRecord>) -> &'static str {
    if own.is_some_and(|own| ProjectLinks::of(own).careful) {
        job.say(
            "(전에 다른 프로젝트라고 답했거나 분리한 폴더라서, 주소가 같아도 질문)",
            " (you once called this folder another project or separated it, so Hive asks even when the address is the same)",
        )
    } else {
        ""
    }
}

/// The computers that use a project, as the list of computers names them.
fn other_computers(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    state: &CloudState,
    collection: &str,
) -> String {
    let record = state.records.get(collection);
    let record = record.and_then(|item| serde_json::from_str::<CloudRecord>(&item.content).ok());
    let members = record.map_or_else(BTreeMap::new, |record| {
        ProjectLinks::from_aliases(&record.aliases).members
    });
    let own = job.records.projects().member;
    let names = job
        .records
        .computers(cloud)
        .iter()
        .filter(|computer| {
            let name = member_name(&computer.computer_id);
            name != own && members.contains_key(&name)
        })
        .map(|computer| super::computers::label(computer, job.language))
        .collect::<Vec<_>>();
    if names.is_empty() {
        return job
            .say(
                "이 프로젝트의 지식을 올린 다른 컴퓨터",
                "another computer that sent knowledge of this project",
            )
            .to_owned();
    }
    names.join(", ")
}

fn side(text: String) -> CloudQuestionSide {
    CloudQuestionSide {
        text: Some(text),
        ..CloudQuestionSide::default()
    }
}

/// How much a collection knows, with a few facts. For a project here (`cloud`), only facts that
/// were recorded here are shown as such.
fn sample(
    job: &Job<'_>,
    store: &RagStore,
    collection: &str,
    cloud: Option<&str>,
) -> Result<String, WikiError> {
    let claims = store.load_collection_claims(collection)?;
    let mut current: Vec<_> = claims.iter().filter(|claim| !is_retired(claim)).collect();
    let ko = job.language == InterfaceLanguage::Ko;
    let mut text = if ko {
        format!("지식 {}개", current.len())
    } else {
        format!("{} facts", current.len())
    };
    if let Some(cloud) = cloud {
        let origins = job.records.origins(cloud);
        let count = |origin| {
            let ids = current.iter().map(|claim| &claim.claim_id);
            ids.filter(|id| origins.of(id) == origin).count()
        };
        let (received, unknown) = (count(Some(Origin::Elsewhere)), count(None));
        current.retain(|claim| origins.of(&claim.claim_id) == Some(Origin::Here));
        if received + unknown > 0 {
            let here = current.len();
            let _ = if ko {
                write!(text, "(이 컴퓨터에서 기록 {here}개, 다른 컴퓨터에서 받음 {received}개, 기록한 곳 모름 {unknown}개)")
            } else {
                write!(text, " ({here} recorded on this computer, {received} received from another one, {unknown} of unknown origin)")
            };
        }
    }
    let shown = current
        .iter()
        .filter(|claim| claim.visibility != RagVisibility::Confidential)
        .take(SHOWN_FACTS)
        .map(|claim| {
            format!(
                "\"{}\"",
                claim.normalized_fact.chars().take(80).collect::<String>()
            )
        })
        .collect::<Vec<_>>();
    if !shown.is_empty() {
        text = format!("{text}: {}", shown.join(", "));
    }
    Ok(text)
}

/// Name the projects whose record in the cloud is damaged. Everything else is in step.
pub(super) fn note_damaged(job: &Job<'_>, report: &mut SyncReport) -> Result<(), WikiError> {
    if report.damaged.is_empty() {
        return Ok(());
    }
    let registry = match store(job.user_root)? {
        Some(store) => store.load_registry()?.collections,
        None => Vec::new(),
    };
    let name = |id: &String| {
        let record = registry.iter().find(|record| record.collection_id == *id);
        let folder = record.and_then(|record| record.local_locator.as_deref());
        folder.map_or_else(|| id.clone(), |folder| short_name(Path::new(folder)))
    };
    let names = report.damaged.iter().map(name).collect::<Vec<_>>();
    let (count, names) = (names.len(), names.join(", "));
    let text = if job.language == InterfaceLanguage::Ko {
        format!("클라우드에 있는 프로젝트 기록 {count}개가 손상되어 그 프로젝트의 지식만 주고받지 않았습니다. 나머지는 맞췄습니다: {names}")
    } else {
        format!("The record of {count} projects in the cloud is damaged, so Hive left out only their knowledge. Everything else is in step: {names}")
    };
    report
        .problems
        .push(("hive.cloud-project-damaged", text.clone()));
    report.notices.push(text);
    Ok(())
}

/// Take the folder of `own` out of a project it shares, or never shared although the names are
/// equal. Returns the collection it has now.
fn leave(
    job: &Job<'_>,
    cloud: Option<&CloudWikiPreferences>,
    state: &CloudState,
    store: &RagStore,
    here: &mut Here,
    own: &str,
    report: &mut SyncReport,
) -> Result<String, Stop> {
    keep_copy(job, own, report)?;
    let (stay, both) = parts(job, state, store, here, own)?;
    let mut moves = claim_ids(store, own)?;
    moves.retain(|id| !stay.contains(id) && !both.contains(id));
    let new = store.separate_project(own, &stay, &both, &here.projects)?;
    let renamed = moves.into_iter().map(|id| {
        let there = claim_id_in(&new, &id);
        (id, there)
    });
    let mark = here.projects.cloud.clone();
    job.records.carry_origins(&mark, &renamed.collect())?;
    if let Some(now) = here.projects.evidence.remove(own) {
        here.projects.evidence.insert(new.clone(), now);
    }
    if let Some(cloud) = cloud {
        here.doubt(cloud, own);
        let registry = store.load_registry()?;
        let links = registry
            .collections
            .iter()
            .find(|record| record.collection_id == new)
            .map(ProjectLinks::of);
        here.confirm(cloud, &new, &links.unwrap_or_default());
    }
    here.save(job, cloud)?;
    Ok(new)
}

/// The facts that stay in the shared project, and those whose origin nobody knows. One the cloud
/// never had from here is in no other project yet. It only goes with the folder: a copy would
/// bring it to a project that is not the same. What the cloud has all the same stays there.
fn parts(
    job: &Job<'_>,
    state: &CloudState,
    store: &RagStore,
    here: &Here,
    own: &str,
) -> Result<(BTreeSet<String>, BTreeSet<String>), WikiError> {
    let origins = job.records.origins(&here.projects.cloud);
    let (mut stay, mut both) = (BTreeSet::new(), BTreeSet::new());
    for id in claim_ids(store, own)? {
        match origins.of(&id) {
            None if !in_cloud(state, own, &id) => {}
            Some(Origin::Here) => {}
            Some(Origin::Elsewhere) => {
                stay.insert(id);
            }
            None => {
                both.insert(id);
            }
        }
    }
    Ok((stay, both))
}

/// `hive knowledge cloud separate`: end a connection of two projects that was wrong.
pub(super) fn separate(
    job: &Job<'_>,
    cloud: Option<&CloudWikiPreferences>,
    target: &Path,
    confirmed: bool,
) -> Result<Separated, Stop> {
    let mut report = SyncReport::default();
    let wanted = hive_wiki::shared::canonical_root(target)?;
    let Some(store) = store(job.user_root)? else {
        return Ok(Separated::NotShared);
    };
    let mut state = cloud.map_or_else(CloudState::default, |cloud| job.records.state(cloud));
    let mut here = Here::read(job, cloud);
    let overview = Overview::read(&store)?;
    let Some(own) = overview
        .here
        .iter()
        .find(|(_, folder)| **folder == wanted)
        .and_then(|(id, _)| overview.find(id))
    else {
        return Ok(Separated::NotShared);
    };
    let links = ProjectLinks::of(own);
    // After a disconnect, the marks here still are about the last cloud.
    if let (None, Some(last)) = (cloud, &links.cloud) {
        here.projects.cloud.clone_from(last);
    }
    if links.from.is_none() && here.projects.others(&links).is_empty() {
        return Ok(Separated::NotShared);
    }
    let own = own.collection_id.clone();
    let (stay, both) = parts(job, &state, &store, &here, &own)?;
    let facts = store.preview_separation(&own, &stay, &both)?;
    if !confirmed {
        return Ok(Separated::Ask {
            name: short_name(&wanted),
            facts,
        });
    }
    here.look(&overview.registry, &state);
    leave(job, cloud, &state, &store, &mut here, &own, &mut report)?;
    crate::project_catalog::after_project_change(job.user_root, &wanted);
    if let Some(cloud) = cloud {
        state.divergent.remove(&own);
        state.compare_all();
        job.records.save_state(cloud, &state)?;
    }
    Ok(Separated::Done {
        name: short_name(&wanted),
        facts,
        backups: report.backups,
    })
}

/// What `separate` found. `facts`: how many go with the folder, stay, and are copied.
pub(super) enum Separated {
    NotShared,
    Ask {
        name: String,
        facts: (usize, usize, usize),
    },
    Done {
        name: String,
        facts: (usize, usize, usize),
        backups: Vec<String>,
    },
}

/// Carry the answer out. The registry keeps it, and the next sync takes it to the others.
pub(super) fn settle(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    asked: &CloudQuestion,
    answer: CloudAnswer,
) -> Result<SyncReport, Stop> {
    let mut report = SyncReport::default();
    let gone = || WikiError::Conflict("the project changed meanwhile; ask again".to_owned());
    let store = store(job.user_root)?.ok_or_else(gone)?;
    let mut state = job.records.state(cloud);
    let overview = Overview::read(&store)?;
    let found = open(&overview, &state)
        .into_iter()
        .find(|open| open.id() == asked.id)
        .ok_or_else(gone)?;
    let same = answer == CloudAnswer::Cloud;
    let mut here = Here::read(job, Some(cloud));
    here.look(&overview.registry, &state);
    if found.own != found.other {
        let answer = if same {
            ProjectAnswer::Same
        } else {
            ProjectAnswer::Different
        };
        store.update_project_links(|registry| {
            hive_wiki::project_link::state(registry, &found.own, &found.other, answer);
        })?;
        if same {
            // It says its address again, which is no change of the folder.
            let links = overview
                .find(&found.own)
                .map_or_else(ProjectLinks::default, ProjectLinks::of);
            here.confirm(cloud, &found.own, &links);
            here.save(job, Some(cloud))?;
        }
    } else if same {
        let cloud_record = state
            .records
            .get(&found.own)
            .and_then(|item| serde_json::from_str::<CloudRecord>(&item.content).ok());
        let mut links = overview
            .find(&found.own)
            .map_or_else(ProjectLinks::default, ProjectLinks::of);
        let mut others = false;
        if let Some(record) = cloud_record {
            let there = ProjectLinks::from_aliases(&record.aliases);
            others = !here.projects.others(&there).is_empty();
            links.hear_left(&there);
        }
        here.confirm(cloud, &found.own, &links);
        here.save(job, Some(cloud))?;
        // Without a folder of another computer it is only a copy of this very project that somebody
        // brought. Then the answer says nothing about the projects this folder was kept apart from.
        if others {
            store.update_project_links(|registry| trust(registry, &found.own))?;
        }
    } else {
        leave(
            job,
            Some(cloud),
            &state,
            &store,
            &mut here,
            &found.own,
            &mut report,
        )?;
        crate::project_catalog::after_project_change(job.user_root, &found.folder);
    }
    state.divergent.remove(&found.own);
    // What was kept apart has to be looked at once more.
    state.compare_all();
    job.records.save_state(cloud, &state)?;
    Ok(report)
}
