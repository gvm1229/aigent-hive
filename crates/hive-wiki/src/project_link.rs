//! Which project of one computer is which project of another one (OV170-411, ADR-0036).
//!
//! A project ID comes from the folder path, so the same project has another ID on every
//! computer. What both computers can compare travels as reserved aliases of the collection
//! record: an older Hive keeps aliases it does not know, so it can neither fail on them nor
//! lose them. This module reads and compares them and moves a project into the collection it
//! shares with the other computers. It runs no Git and opens no connection.

use crate::collection::{
    derive_collection_id, CollectionKind, CollectionRecord, CollectionRegistry, CollectionState,
};
use crate::rag::{claim_digest, is_retired, render_claim_markdown, CanonicalClaim};
use crate::shared::{load_project_registry_metadata, ProjectRegistry, PROJECT_REGISTRY_RELATIVE};
use crate::store::{claim_locator, rag_error, registry_bytes};
use crate::store::{RagStore, COLLECTION_REGISTRY_RELATIVE};
use crate::{CapabilityKnowledgeLock, WikiError};
use hive_core::sha256_digest;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Sorts behind names people type, so an older Hive does not show one as a project name.
const PREFIX: &str = "zz-hive-";
const KEY: &str = "zz-hive-key-";
const ROOT: &str = "zz-hive-root-";
const NAME: &str = "zz-hive-name-";
const SAME: &str = "zz-hive-same-";
const NOT_SAME: &str = "zz-hive-not-";
/// The folder here is known to belong to this collection. Never leaves this computer.
const HERE: &str = "zz-hive-here";
/// The collection arrived from another computer and no folder here owned it.
const ELSEWHERE: &str = "zz-hive-elsewhere";
/// The project of this collection moved to the shared collection.
const MOVED: &str = "zz-hive-moved";
const LOCAL_MARKS: [&str; 3] = [HERE, ELSEWHERE, MOVED];
const COLLECTION_PREFIX: &str = "collection-";

/// Whether Hive wrote this alias to recognize a project. People never see or type one.
#[must_use]
pub fn is_link_alias(alias: &str) -> bool {
    alias.starts_with(PREFIX)
}

/// Whether an alias may leave this computer.
pub(crate) fn may_travel(alias: &str) -> bool {
    !LOCAL_MARKS.contains(&alias)
}

/// What identifies one project folder, as digests.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectEvidence {
    /// First commit, remote address and folder inside the repository together.
    pub keys: BTreeSet<String>,
    /// First commit and folder inside the repository.
    pub roots: BTreeSet<String>,
    /// Folder name.
    pub name: Option<String>,
}

/// The reserved aliases of one collection record.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // Independent marks.
pub struct ProjectLinks {
    /// Evidence of the project.
    pub evidence: ProjectEvidence,
    /// Collections the user called the same project.
    pub same: BTreeSet<String>,
    /// Collections the user called another project.
    pub not_same: BTreeSet<String>,
    /// See [`HERE`].
    pub here: bool,
    /// See [`ELSEWHERE`].
    pub elsewhere: bool,
    /// See [`MOVED`].
    pub moved: bool,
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

impl ProjectLinks {
    /// Read the marks of a record.
    #[must_use]
    pub fn of(record: &CollectionRecord) -> Self {
        Self::read(&record.aliases)
    }

    fn read(aliases: &[String]) -> Self {
        let values = |prefix: &str| {
            aliases
                .iter()
                .filter_map(|alias| alias.strip_prefix(prefix))
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
        };
        let collections = |prefix: &str| {
            values(prefix)
                .into_iter()
                .map(|digest| format!("{COLLECTION_PREFIX}{digest}"))
                .collect()
        };
        let marked = |mark: &str| aliases.iter().any(|alias| alias == mark);
        Self {
            evidence: ProjectEvidence {
                keys: values(KEY),
                roots: values(ROOT),
                name: values(NAME).into_iter().next(),
            },
            same: collections(SAME),
            not_same: collections(NOT_SAME),
            here: marked(HERE),
            elsewhere: marked(ELSEWHERE),
            moved: marked(MOVED),
        }
    }

    fn aliases(&self) -> Vec<String> {
        let bare = |id: &String| id.trim_start_matches(COLLECTION_PREFIX).to_owned();
        let mut aliases = Vec::new();
        let mut add = |prefix: &str, values: Vec<String>| {
            aliases.extend(values.into_iter().map(|value| format!("{prefix}{value}")));
        };
        add(KEY, self.evidence.keys.iter().cloned().collect());
        add(ROOT, self.evidence.roots.iter().cloned().collect());
        add(NAME, self.evidence.name.iter().cloned().collect());
        add(SAME, self.same.iter().map(bare).collect());
        add(NOT_SAME, self.not_same.iter().map(bare).collect());
        for (mark, set) in [
            (HERE, self.here),
            (ELSEWHERE, self.elsewhere),
            (MOVED, self.moved),
        ] {
            if set {
                aliases.push(mark.to_owned());
            }
        }
        aliases
    }

    /// Replace the marks of `record` and keep every other alias.
    pub fn write(&self, record: &mut CollectionRecord) {
        record.aliases.retain(|alias| !is_link_alias(alias));
        record.aliases.extend(self.aliases());
    }

    /// Whether the user or the evidence already tells what the project is.
    #[must_use]
    pub fn has_evidence(&self) -> bool {
        !self.evidence.keys.is_empty()
            || !self.evidence.roots.is_empty()
            || self.evidence.name.is_some()
    }

    fn shares_key(&self, other: &Self) -> bool {
        !self.evidence.keys.is_disjoint(&other.evidence.keys)
    }
}

/// Compare two different collections.
#[must_use]
pub fn relation(left: &CollectionRecord, right: &CollectionRecord) -> ProjectRelation {
    let (a, b) = (ProjectLinks::of(left), ProjectLinks::of(right));
    if left.kind != right.kind
        || a.not_same.contains(&right.collection_id)
        || b.not_same.contains(&left.collection_id)
    {
        return ProjectRelation::Different;
    }
    if a.shares_key(&b)
        || a.same.contains(&right.collection_id)
        || b.same.contains(&left.collection_id)
    {
        return ProjectRelation::Same;
    }
    let (mine, theirs) = (&a.evidence, &b.evidence);
    let one_without_history = mine.roots.is_empty() || theirs.roots.is_empty();
    let same_name = mine.name.is_some() && mine.name == theirs.name;
    if !mine.roots.is_disjoint(&theirs.roots) || (one_without_history && same_name) {
        ProjectRelation::Unsure
    } else {
        ProjectRelation::Different
    }
}

/// Every collection that is the same project as `start`, itself included.
#[must_use]
pub fn same_project<'a>(
    records: &[&'a CollectionRecord],
    start: &'a CollectionRecord,
) -> Vec<&'a CollectionRecord> {
    let mut group = vec![start];
    let mut next = 0;
    while next < group.len() {
        let from = group[next];
        next += 1;
        for record in records {
            if group
                .iter()
                .all(|known| known.collection_id != record.collection_id)
                && relation(from, record) == ProjectRelation::Same
            {
                group.push(record);
            }
        }
    }
    group
}

/// The cloud names a collection that a folder here uses too. Whether both are one project is
/// certain only with the same key or after the user confirmed it: two computers can keep
/// different projects in folders with the same path.
pub(crate) fn uncertain_twin(known: &CollectionRecord, cloud_aliases: &[String]) -> bool {
    let mine = ProjectLinks::of(known);
    !(mine.here || mine.elsewhere || mine.shares_key(&ProjectLinks::read(cloud_aliases)))
}

/// Add what the cloud knows about a project to the local record. Returns whether it changed.
pub(crate) fn learn(record: &mut CollectionRecord, cloud_aliases: &[String]) -> bool {
    let before = record.aliases.len();
    for alias in cloud_aliases {
        if is_link_alias(alias) && may_travel(alias) && !record.aliases.contains(alias) {
            record.aliases.push(alias.clone());
        }
    }
    record.aliases.len() != before
}

/// Aliases of a record that arrived from another computer.
pub(crate) fn arrived(aliases: Vec<String>) -> Vec<String> {
    let mut aliases = aliases
        .into_iter()
        .filter(|alias| may_travel(alias))
        .collect::<Vec<_>>();
    aliases.push(ELSEWHERE.to_owned());
    aliases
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
/// A listed folder keeps its ID, also one it shares with another computer. A new folder gets
/// the ID from its path, unless that ID names a project of another folder or computer.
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
        let used = projects.projects.iter().any(|project| project.id == id)
            || collections.is_some_and(|registry| {
                registry.collections.iter().any(|record| {
                    record.source_project_id.as_deref() == Some(id.as_str()) && foreign(record)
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
fn moved_claim(
    claim: &CanonicalClaim,
    to: &str,
    renamed: &BTreeMap<String, String>,
) -> CanonicalClaim {
    let new_id = |id: &String| renamed.get(id).unwrap_or(id).clone();
    let mut claim = claim.clone();
    to.clone_into(&mut claim.collection_id);
    claim.locator = claim_locator(to, &claim.claim_id);
    claim.document_id = None;
    claim.supersedes = claim.supersedes.iter().map(new_id).collect();
    claim.replacement = claim.replacement.as_ref().map(new_id);
    claim.digest = claim_digest(&claim);
    claim
}

/// The same current fact, recorded once on each computer.
fn same_fact(left: &CanonicalClaim, right: &CanonicalClaim) -> bool {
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
    /// sides recorded is kept once; different facts under one key are both kept.
    ///
    /// # Errors
    ///
    /// Returns an error for unknown or unsuitable collections, a dirty store or a failed
    /// transaction, which restores every file.
    pub fn join_project(&self, from: &str, to: &str) -> Result<(), WikiError> {
        self.relocate_project(from, |_, _, _| Ok(to.to_owned()))
    }

    /// Give the folder of `from` a project of its own. `from` stays for the project of the
    /// other computer. Returns the new collection.
    ///
    /// # Errors
    ///
    /// The same as [`Self::join_project`].
    pub fn split_project(&self, from: &str) -> Result<String, WikiError> {
        let mut created = String::new();
        self.relocate_project(from, |registry, projects, old| {
            let root = old.local_locator.clone().unwrap_or_default();
            let id = free_id(projects, Some(registry), Path::new(&root), |_| true)?;
            let mut record = old.clone();
            let mut links = ProjectLinks::of(old);
            links.not_same.insert(old.collection_id.clone());
            record.aliases.clear();
            if old.kind == CollectionKind::RegisteredProject {
                record.source_project_id = Some(id.clone());
                record.aliases.push(id.clone());
            }
            let namespace = if old.kind == CollectionKind::RegisteredProject {
                "project"
            } else {
                "directory"
            };
            record.collection_id = derive_collection_id(namespace, &id)
                .map_err(|error| WikiError::InvalidInput(error.to_string()))?;
            record.state = CollectionState::Detached;
            record.local_locator = None;
            links.write(&mut record);
            created.clone_from(&record.collection_id);
            registry.collections.push(record);
            Ok(created.clone())
        })?;
        Ok(created)
    }

    #[allow(clippy::too_many_lines)] // One transaction over both registries and the claims.
    fn relocate_project(
        &self,
        from: &str,
        target: impl FnOnce(
            &mut CollectionRegistry,
            &ProjectRegistry,
            &CollectionRecord,
        ) -> Result<String, WikiError>,
    ) -> Result<(), WikiError> {
        let refuse = |text: &str| WikiError::Conflict(text.to_owned());
        let _lock = CapabilityKnowledgeLock::acquire(self.root())?;
        self.reject_dirty_mutation()?;
        let mut registry = self
            .load_registry_optional()?
            .ok_or_else(|| refuse("there is no collection registry"))?;
        let mut projects = listed_projects(self.root_path())?;
        let find = |registry: &CollectionRegistry, id: &str| {
            registry
                .collections
                .iter()
                .find(|record| record.collection_id == id)
                .cloned()
                .ok_or_else(|| WikiError::InvalidInput(format!("unknown collection `{id}`")))
        };
        let mut old = find(&registry, from)?;
        let known = registry.collections.len();
        let to = target(&mut registry, &projects, &old)?;
        let splitting = registry.collections.len() > known;
        let mut new = find(&registry, &to)?;
        let folder = old
            .local_locator
            .clone()
            .or_else(|| new.local_locator.clone())
            .ok_or_else(|| refuse("the project has no folder here"))?;
        if old.collection_id == new.collection_id
            || old.kind != new.kind
            || !matches!(
                old.kind,
                CollectionKind::RegisteredProject | CollectionKind::Directory
            )
            || new.local_locator.as_ref().is_some_and(|own| *own != folder)
        {
            return Err(refuse("these two collections cannot become one project"));
        }

        let mut writes = Vec::new();
        if old.kind == CollectionKind::RegisteredProject {
            let entry = projects
                .projects
                .iter_mut()
                .find(|project| Some(&project.id) == old.source_project_id.as_ref())
                .ok_or_else(|| refuse("the project is not registered"))?;
            entry.id = new
                .source_project_id
                .clone()
                .ok_or_else(|| refuse("the shared project has no ID"))?;
            projects.projects.sort_by(|a, b| a.id.cmp(&b.id));
            let bytes = serde_yaml::to_string(&projects)
                .map_err(|error| WikiError::Io(format!("cannot write projects: {error}")))?
                .into_bytes();
            crate::shared::validate_project_registry_bytes(self.root_path(), &bytes)?;
            writes.push((PathBuf::from(PROJECT_REGISTRY_RELATIVE), bytes));
        }
        writes.extend(self.relocated_claims(&registry, from, &to)?);

        let (mut old_links, mut new_links) = (ProjectLinks::of(&old), ProjectLinks::of(&new));
        if splitting {
            // What is known about the folder here says nothing about the other project.
            old_links = ProjectLinks {
                elsewhere: true,
                ..ProjectLinks::default()
            };
        } else {
            let known = &mut new_links.evidence;
            known.keys.extend(old_links.evidence.keys.iter().cloned());
            known.roots.extend(old_links.evidence.roots.iter().cloned());
            if known.name.is_none() {
                known.name.clone_from(&old_links.evidence.name);
            }
            new_links.same.extend(old_links.same.iter().cloned());
            new_links
                .not_same
                .extend(old_links.not_same.iter().cloned());
            new_links.same.remove(&to);
            new_links.not_same.remove(&to);
            old_links.here = false;
            old_links.moved = true;
        }
        new_links.here = true;
        new_links.elsewhere = false;
        new_links.moved = false;
        let own_id = old.source_project_id.clone();
        let (kept, names) = std::mem::take(&mut old.aliases)
            .into_iter()
            .partition(|alias| is_link_alias(alias) || Some(alias) == own_id.as_ref());
        old.aliases = kept;
        new.aliases.extend::<Vec<String>>(names);
        old_links.write(&mut old);
        new_links.write(&mut new);
        new.extra_locators.append(&mut old.extra_locators);
        new.extra_locators.retain(|extra| *extra != folder);
        new.local_locator = Some(folder);
        new.state = CollectionState::Attached;
        new.explicitly_detached = false;
        new.default_visibility = old.default_visibility;
        old.local_locator = None;
        old.state = CollectionState::Detached;
        for record in &mut registry.collections {
            if record.collection_id == old.collection_id {
                *record = old.clone();
            } else if record.collection_id == new.collection_id {
                *record = new.clone();
            }
        }
        let registry = self.canonicalize_registry(&registry)?;
        Self::validate_unique_locators(&registry)?;
        writes.push((
            PathBuf::from(COLLECTION_REGISTRY_RELATIVE),
            registry_bytes(&registry)?,
        ));
        self.commit_canonical_writes_locked(writes)?;
        Ok(())
    }

    /// The claim files of `from` as files of `to`. Empty bytes delete a file.
    fn relocated_claims(
        &self,
        registry: &CollectionRegistry,
        from: &str,
        to: &str,
    ) -> Result<Vec<(PathBuf, Vec<u8>)>, WikiError> {
        let claims =
            |id: &str| self.load_claims_for_collection(registry, &BTreeSet::new(), Some(id));
        let (ours, theirs) = (claims(from)?, claims(to)?);
        let renamed = ours
            .iter()
            .filter_map(|claim| {
                let twin = theirs
                    .iter()
                    .find(|known| known.claim_id != claim.claim_id && same_fact(known, claim))?;
                Some((claim.claim_id.clone(), twin.claim_id.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        let mut writes = Vec::new();
        for claim in &ours {
            writes.push((
                PathBuf::from(claim_locator(from, &claim.claim_id)),
                Vec::new(),
            ));
            if renamed.contains_key(&claim.claim_id) {
                continue;
            }
            let moved = moved_claim(claim, to, &renamed);
            let known = theirs.iter().find(|known| known.claim_id == claim.claim_id);
            if known.is_none_or(|known| wins(&moved, known)) {
                let text = render_claim_markdown(&moved).map_err(rag_error)?;
                writes.push((PathBuf::from(&moved.locator), text.into_bytes()));
            }
        }
        Ok(writes)
    }
}

#[cfg(test)]
mod tests;
