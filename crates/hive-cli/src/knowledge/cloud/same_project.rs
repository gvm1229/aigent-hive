//! Connect a project here with the same project of another computer (OV170-411, ADR-0036).
//!
//! `prepare` runs before the comparison and notes what identifies the folders here. `connect`
//! runs after it, when the projects of the other computers are known, and moves a project into
//! the collection all computers share. That happens without asking only for the same repository
//! address with the same first commit. Anything weaker is a question, and until its answer the
//! knowledge of both stays apart.

use super::job::{Job, Stop};
use super::project_identity::evidence;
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
    listed_projects, relation, same_project, ProjectLinks, ProjectRelation,
};
use hive_wiki::rag::{is_retired, RagVisibility};
use hive_wiki::shared::{usable_registered_root, ProjectRegistry};
use hive_wiki::store::{RagStore, COLLECTION_REGISTRY_RELATIVE};
use hive_wiki::WikiError;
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

/// Note what identifies every project here, and which collections belong to other computers.
pub(super) fn prepare(
    job: &Job<'_>,
    state: &CloudState,
    cloud_is_empty: bool,
) -> Result<(), WikiError> {
    let Some(store) = store(job.user_root)? else {
        return Ok(());
    };
    let registry = store.load_registry()?;
    let projects = listed_projects(job.user_root)?;
    let mut marks = BTreeMap::new();
    let mut keys = BTreeSet::new();
    for record in &registry.collections {
        // Also a folder that is away now, such as one on a drive that is not connected.
        let links = ProjectLinks::of(record);
        if !links.elsewhere && !links.moved {
            keys.extend(links.evidence.keys);
        }
    }
    for record in registry.collections.iter().filter(|one| is_project(one)) {
        let before = ProjectLinks::of(record);
        let mut links = before.clone();
        let id = &record.collection_id;
        if let Some(folder) = folder(record) {
            // A repository can get its address after the first sync.
            if links.evidence.keys.is_empty() {
                let found = evidence(&folder);
                let known = &links.evidence.roots;
                let other_history = !known.is_empty() && known.is_disjoint(&found.roots);
                // A second clone on this computer keeps its own knowledge, as before. Only one
                // of the clones can stand for the project on other computers.
                if !other_history && found.keys.is_disjoint(&keys) {
                    keys.extend(found.keys.iter().cloned());
                    links.evidence = found;
                }
            }
            let agreed = state.collections.contains(id) && !state.divergent.contains(id);
            if agreed || cloud_is_empty {
                links.here = true;
                links.elsewhere = false;
            }
        } else if !links.here && !links.moved && belongs_elsewhere(record, &projects) {
            links.elsewhere = true;
        }
        if links != before {
            marks.insert(id.clone(), links);
        }
    }
    if !marks.is_empty() {
        store.update_project_links(|registry| edit(registry, &marks))?;
    }
    Ok(())
}

fn edit(registry: &mut CollectionRegistry, marks: &BTreeMap<String, ProjectLinks>) {
    for record in &mut registry.collections {
        if let Some(links) = marks.get(&record.collection_id) {
            links.write(record);
        }
    }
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
                    && (id == own || ProjectLinks::of(record).elsewhere)
            })
            .collect()
    }

    /// The collection every computer uses for this project: the first one of those in the
    /// cloud, so all computers pick the same without talking to each other.
    fn target<'a>(&'a self, state: &CloudState, own: &'a CollectionRecord) -> Option<&'a str> {
        let shared = self.shared(state, &own.collection_id);
        same_project(&shared, own)
            .into_iter()
            .filter(|record| state.collections.contains(&record.collection_id))
            .map(|record| record.collection_id.as_str())
            .min()
    }
}

/// Move every project here that is certainly a project of another computer. Returns whether
/// something moved, so the comparison has to run again.
pub(super) fn connect(
    job: &Job<'_>,
    state: &CloudState,
    report: &mut SyncReport,
) -> Result<bool, Stop> {
    let Some(store) = store(job.user_root)? else {
        return Ok(false);
    };
    let mut moves = mapped(job, &store.load_registry()?)?;
    let overview = Overview::read(&store)?;
    for id in overview.here.keys() {
        let Some(own) = overview.find(id).filter(|_| !state.divergent.contains(id)) else {
            continue;
        };
        if let Some(target) = overview.target(state, own).filter(|target| target != id) {
            let taken = moves.iter().any(|(from, to)| from == id || to == target);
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
        if let Err(error) = store.join_project(from, to) {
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
        crate::project_catalog::after_project_change(job.user_root, &place);
        names.push(short_name(&place));
    }
    let connected = !names.is_empty();
    if connected {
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
    }
    Ok(connected)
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
            // The same ID by the same folder path, but nothing proves the same project.
            if state
                .records
                .get(id)
                .is_some_and(|_| !ProjectLinks::of(own).here)
            {
                ask(id);
            }
            continue;
        }
        let shared = overview.shared(state, id);
        let mine = same_project(&shared, own);
        let known = |record: &CollectionRecord| {
            mine.iter()
                .any(|one| one.collection_id == record.collection_id)
        };
        let mut seen = BTreeSet::new();
        for record in shared.iter().filter(|record| !known(record)) {
            if seen.contains(&record.collection_id) {
                continue;
            }
            // Several collections can already be one project; one question covers them.
            let group = same_project(&shared, record);
            seen.extend(group.iter().map(|one| one.collection_id.clone()));
            let relations = || {
                mine.iter()
                    .flat_map(|one| group.iter().map(|other| relation(one, other)))
            };
            let refused = mine.iter().any(|one| {
                let links = ProjectLinks::of(one);
                group.iter().any(|other| {
                    links.not_same.contains(&other.collection_id)
                        || ProjectLinks::of(other)
                            .not_same
                            .contains(&one.collection_id)
                })
            });
            if !refused && relations().any(|found| found == ProjectRelation::Unsure) {
                if let Some(first) = group.iter().map(|one| &one.collection_id).min() {
                    ask(first);
                }
            }
        }
    }
    open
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
    if found.own == found.other && !same {
        keep_copy(job, &found.own, &mut report)?;
        store.split_project(&found.own)?;
        crate::project_catalog::after_project_change(job.user_root, &found.folder);
    } else {
        store.update_project_links(|registry| {
            for record in &mut registry.collections {
                if record.collection_id != found.own {
                    continue;
                }
                let mut links = ProjectLinks::of(record);
                if found.own == found.other {
                    links.here = true;
                } else if same {
                    links.same.insert(found.other.clone());
                } else {
                    links.not_same.insert(found.other.clone());
                }
                links.write(record);
            }
        })?;
    }
    state.divergent.remove(&found.own);
    // What was kept apart has to be looked at once more.
    state.compare_all();
    job.records.save_state(cloud, &state)?;
    Ok(report)
}
