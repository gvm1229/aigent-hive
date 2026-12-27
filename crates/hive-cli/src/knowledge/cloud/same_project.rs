//! Connect a project here with the same project of another computer (OV170-411, ADR-0036).
//!
//! `prepare` runs before the comparison and notes what identifies the folders here. `connect`
//! runs after it, when the projects of the other computers are known, and moves a project into
//! the collection all computers share. That happens without asking only for the same repository
//! address with the same first commit. Anything weaker is a question, and until its answer the
//! knowledge of both stays apart.

use super::job::{Job, Stop};
use super::project_identity::evidence;
use super::record::{Origin, ProjectNotes};
use super::sync_run::{back_up, SyncReport};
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
    claim_id_in, listed_projects, refused, relation, same_project, CloudProjects, ConfirmedProject,
    ProjectAnswer, ProjectEvidence, ProjectLinks, ProjectRelation,
};
use hive_wiki::rag::{is_retired, RagVisibility};
use hive_wiki::shared::{usable_registered_root, ProjectRegistry};
use hive_wiki::store::{RagStore, COLLECTION_REGISTRY_RELATIVE};
use hive_wiki::WikiError;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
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
            member: notes.member.clone(),
            earlier: notes.earlier.clone(),
            evidence: BTreeMap::new(),
            confirmed: cloud.map_or_else(BTreeMap::new, |cloud| notes.confirmed(cloud)),
            merged: BTreeSet::new(),
        };
        Self { projects, notes }
    }

    fn rename(&mut self, computer_id: &str) {
        let digest = sha256_digest(format!("hive-project-member\0{computer_id}").as_bytes());
        let member = digest["sha256:".len()..][..16].to_owned();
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
            let entry = known(id);
            let now = folder(record).and_then(|folder| evidence(&folder));
            let stays = match (&entry, &now) {
                (Some(entry), Some(now)) => !entry.keys.is_disjoint(&now.keys),
                _ => false,
            };
            if stays || now.is_none() {
                // Also a folder that is away now, such as one on a drive that is not connected.
                taken.extend(entry.into_iter().flat_map(|entry| entry.keys));
            }
            if let Some(now) = now {
                found.push((id.clone(), now, stays));
            }
        }
        found.sort_by_key(|(_, _, stays)| !stays);
        for (id, now, stays) in found {
            let free = stays || now.keys.is_disjoint(&taken);
            taken.extend(now.keys.iter().cloned());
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
        notes.origins.clone_from(&self.notes.origins);
        if let Some(cloud) = cloud {
            let before = notes.confirmed(cloud);
            for id in before.keys().chain(self.projects.confirmed.keys()) {
                notes.confirm(cloud, id, self.projects.confirmed.get(id).cloned());
            }
        }
        if notes != job.records.projects() {
            job.records.save_projects(&notes)?;
        }
        Ok(())
    }

    /// Remember which facts other computers recorded.
    pub(super) fn received(
        &mut self,
        job: &Job<'_>,
        cloud: &CloudWikiPreferences,
        paths: &[String],
    ) -> Result<(), WikiError> {
        for path in paths {
            let Some((folder, file)) = path.split_once("/Claims/") else {
                continue;
            };
            let collection = folder.rsplit('/').next().unwrap_or_default();
            if let (Some(origin), Some(id)) = (
                self.notes.origins.get_mut(collection),
                file.strip_suffix(".md"),
            ) {
                if !origin.unknown.contains(id) {
                    origin.theirs.insert(id.to_owned());
                }
            }
        }
        self.save(job, Some(cloud))
    }

    /// Keep one copy of a fact that reached a project here on two ways. Returns whether one went
    /// away, so the comparison has to run again.
    pub(super) fn merge_twins(
        &mut self,
        job: &Job<'_>,
        cloud: &CloudWikiPreferences,
        received: &[String],
    ) -> Result<bool, WikiError> {
        let arrived = received
            .iter()
            .filter_map(|path| path.split_once("/Claims/")?.0.rsplit('/').next())
            .filter(|collection| self.notes.origins.contains_key(*collection))
            .collect::<BTreeSet<_>>();
        let Some(store) = store(job.user_root)?.filter(|_| !arrived.is_empty()) else {
            return Ok(false);
        };
        let mut changed = false;
        for collection in arrived {
            let gone = store.merge_twin_claims(collection)?;
            changed |= !gone.is_empty();
            self.projects.merged.extend(gone.keys().cloned());
            if let Some(origin) = self.notes.origins.get_mut(collection) {
                for (old, kept) in gone {
                    let theirs = origin.theirs.remove(&old);
                    if origin.unknown.remove(&old) || theirs != origin.theirs.contains(&kept) {
                        origin.theirs.remove(&kept);
                        origin.unknown.insert(kept);
                    }
                }
            }
        }
        self.save(job, Some(cloud))?;
        Ok(changed)
    }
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
    let registry = store.load_registry()?;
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
            if !here.notes.origins.contains_key(id) {
                let mut origin = Origin::default();
                if !here.projects.others(&before).is_empty() {
                    origin.unknown = claim_ids(&store, id)?;
                }
                here.notes.origins.insert(id.clone(), origin);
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

    /// Projects the cloud has. Other projects of this computer never take part.
    fn shared<'a>(&'a self, state: &CloudState, own: &str) -> Vec<&'a CollectionRecord> {
        self.registry
            .collections
            .iter()
            .filter(|record| {
                let id = &record.collection_id;
                is_project(record)
                    && state.collections.contains(id)
                    && !state.divergent.contains(id)
                    && !record.explicitly_detached
                    && (id == own || {
                        // A moved one carries what was said about it.
                        let links = ProjectLinks::of(record);
                        links.elsewhere || links.moved
                    })
            })
            .collect()
    }

    /// The collection every computer uses for this project: the first one of those in the
    /// cloud that some computer still uses, so all pick the same without talking to each other.
    fn target<'a>(&'a self, state: &CloudState, own: &'a CollectionRecord) -> Option<&'a str> {
        let shared = self.shared(state, &own.collection_id);
        same_project(&shared, own)
            .into_iter()
            .filter(|record| {
                state.collections.contains(&record.collection_id)
                    && (record.collection_id == own.collection_id
                        || !ProjectLinks::of(record).members.is_empty())
            })
            .map(|record| record.collection_id.as_str())
            .min()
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
    let mut changed = set_aside(&store, state, here)?;
    changed |= follow(&store, state)?;
    let mut moves = mapped(job, &store.load_registry()?)?;
    let overview = Overview::read(&store)?;
    for id in overview.here.keys() {
        let Some(own) = overview.find(id).filter(|_| !state.divergent.contains(id)) else {
            continue;
        };
        if let Some(target) = overview.target(state, own).filter(|target| target != id) {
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
        if let Err(error) = join(&store, here, from, to) {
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

/// Move the folder of `from` and its facts, and note where the facts came from.
fn join(store: &RagStore, here: &mut Here, from: &str, to: &str) -> Result<(), WikiError> {
    let ours = claim_ids(store, from)?;
    let theirs = claim_ids(store, to)?;
    let before = here.notes.origins.get(from).cloned();
    let before = before.unwrap_or_else(|| Origin {
        unknown: ours.clone(),
        ..Origin::default()
    });
    // Facts of other computers stay in the old collection as well: one of them can still use it,
    // also when its folder is in doubt now and the cloud does not name it.
    let both = before.theirs.union(&before.unknown).cloned().collect();
    // Facts both recorded are kept once, under the name the shared project has for them.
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
    let moved = |ids: &BTreeSet<String>| {
        ids.iter()
            .map(|id| claim_id_in(to, id))
            .collect::<BTreeSet<_>>()
    };
    let mut origin = Origin {
        unknown: moved(&ours).intersection(&theirs).cloned().collect(),
        theirs,
    };
    let twins = other.iter().filter(|(fact, _)| mine.contains_key(*fact));
    origin.unknown.extend(twins.map(|(_, id)| id.clone()));
    origin.unknown.extend(moved(&before.unknown));
    origin.theirs.extend(moved(&before.theirs));
    origin.theirs.retain(|id| !origin.unknown.contains(id));
    store.join_project(from, to, &both)?;
    here.notes.origins.remove(from);
    here.notes.origins.insert(to.to_owned(), origin);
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
fn set_aside(store: &RagStore, state: &mut CloudState, here: &mut Here) -> Result<bool, WikiError> {
    let registry = store.load_registry()?;
    let mut changed = false;
    for record in registry.collections.iter().filter(|one| is_project(one)) {
        let id = &record.collection_id;
        if !state.divergent.contains(id) || folder(record).is_some() {
            continue;
        }
        // What the cloud has under this name stays there for the computers that use it.
        let mut stay = claim_ids(store, id)?;
        stay.retain(|claim| in_cloud(state, id, claim));
        let new = store.set_project_aside(id, &stay)?;
        if let Some(origin) = here.notes.origins.remove(id) {
            here.notes.origins.insert(new, origin);
        }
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
    let mut open = Vec::new();
    for (id, folder) in &overview.here {
        let Some(own) = overview.find(id) else {
            continue;
        };
        let mut ask = |other: &str| {
            open.push(Open {
                own: id.clone(),
                other: other.to_owned(),
                folder: folder.clone(),
            });
        };
        if state.divergent.contains(id) {
            // The same ID, but nothing proves the same project any more.
            if state.records.contains_key(id) {
                ask(id);
            }
            continue;
        }
        let shared = overview.shared(state, id);
        let mine = same_project(&shared, own);
        let mut seen = mine
            .iter()
            .map(|one| one.collection_id.clone())
            .collect::<BTreeSet<_>>();
        let others = shared
            .iter()
            .copied()
            .filter(|record| !seen.contains(&record.collection_id))
            .collect::<Vec<_>>();
        for record in &others {
            if seen.contains(&record.collection_id) {
                continue;
            }
            // Several collections can already be one project; one question covers them.
            let group = same_project(&others, record);
            seen.extend(group.iter().map(|one| one.collection_id.clone()));
            let pairs = || {
                mine.iter()
                    .flat_map(|one| group.iter().map(move |other| (*one, *other)))
            };
            if pairs().any(|(one, other)| refused(one, other)) {
                continue;
            }
            // Equal evidence that did not connect them fits more than one project.
            let related = pairs()
                .filter(|(one, other)| relation(one, other) != ProjectRelation::Different)
                .map(|(_, other)| &other.collection_id)
                .min();
            if let Some(other) = related {
                ask(other);
            }
        }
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
            let theirs = if asked.own == asked.other {
                None
            } else {
                Some(sample(job, &store, &asked.other)?)
            };
            Ok(CloudQuestion {
                id: asked.id(),
                kind: CloudQuestionKind::SameProject,
                name: short_name(&asked.folder),
                here: side(format!(
                    "{} · {}",
                    asked.folder.display(),
                    sample(job, &store, &asked.own)?
                )),
                cloud: theirs.map_or_else(CloudQuestionSide::default, side),
                answers: vec![CloudAnswer::Cloud, CloudAnswer::ThisComputer],
                paths: Vec::new(),
            })
        })
        .collect()
}

fn side(text: String) -> CloudQuestionSide {
    CloudQuestionSide {
        text: Some(text),
        ..CloudQuestionSide::default()
    }
}

fn sample(job: &Job<'_>, store: &RagStore, collection: &str) -> Result<String, WikiError> {
    let claims = store.load_collection_claims(collection)?;
    let current: Vec<_> = claims.iter().filter(|claim| !is_retired(claim)).collect();
    let mut text = if job.language == InterfaceLanguage::Ko {
        format!("지식 {}개", current.len())
    } else {
        format!("{} facts", current.len())
    };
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

/// Take the folder of `own` out of a project it shares, or never shared although the names are
/// equal. Returns the collection it has now.
fn leave(
    job: &Job<'_>,
    cloud: Option<&CloudWikiPreferences>,
    store: &RagStore,
    here: &mut Here,
    own: &str,
    report: &mut SyncReport,
) -> Result<String, Stop> {
    keep_copy(job, own, report)?;
    let (stay, both) = parts(store, here, own)?;
    let new = store.separate_project(own, &stay, &both, &here.projects)?;
    here.notes.origins.remove(own);
    here.notes.origins.insert(new.clone(), Origin::default());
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

/// The facts that stay in the shared project, and those whose origin nobody knows.
fn parts(
    store: &RagStore,
    here: &Here,
    own: &str,
) -> Result<(BTreeSet<String>, BTreeSet<String>), WikiError> {
    Ok(match here.notes.origins.get(own) {
        Some(origin) => (origin.theirs.clone(), origin.unknown.clone()),
        None => (BTreeSet::new(), claim_ids(store, own)?),
    })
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
    if links.from.is_none() && here.projects.others(&links).is_empty() {
        return Ok(Separated::NotShared);
    }
    let own = own.collection_id.clone();
    let (stay, both) = parts(&store, &here, &own)?;
    let facts = store.preview_separation(&own, &stay, &both)?;
    if !confirmed {
        return Ok(Separated::Ask {
            name: short_name(&wanted),
            facts,
        });
    }
    here.look(&overview.registry, &state);
    leave(job, cloud, &store, &mut here, &own, &mut report)?;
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
    } else if same {
        let cloud_record = state
            .records
            .get(&found.own)
            .and_then(|item| serde_json::from_str::<CloudRecord>(&item.content).ok());
        let mut links = overview
            .find(&found.own)
            .map_or_else(ProjectLinks::default, ProjectLinks::of);
        if let Some(record) = cloud_record {
            links.hear_left(&ProjectLinks::from_aliases(&record.aliases));
        }
        here.confirm(cloud, &found.own, &links);
        here.save(job, Some(cloud))?;
    } else {
        leave(job, Some(cloud), &store, &mut here, &found.own, &mut report)?;
        crate::project_catalog::after_project_change(job.user_root, &found.folder);
    }
    state.divergent.remove(&found.own);
    // What was kept apart has to be looked at once more.
    state.compare_all();
    job.records.save_state(cloud, &state)?;
    Ok(report)
}
