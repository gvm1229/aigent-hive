//! Three-way decisions for optional cloud knowledge sync (OV170-272).
//!
//! This module is pure: it reads no file and opens no connection. It compares what this
//! computer has, what the cloud reported and what both sides last agreed on (the base), and
//! returns one step per portable path. `bundle_store::cloud_apply` carries the steps out.
//!
//! A path without a base entry never leads to a deletion, so a lost state file or a first
//! connection cannot remove knowledge on either side.

use crate::collection::USER_ROOT_COLLECTION_ID;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Version of the saved sync state.
pub const CLOUD_STATE_SCHEMA_VERSION: u32 = 1;
/// Deletions up to this count never need a confirmation.
const MASS_DELETE_MIN: usize = 10;
/// Above the count, one fifth of all entries needs a confirmation.
const MASS_DELETE_SHARE: usize = 5;

/// Whether the cloud copy shares what this collection holds. Project collections are numbered
/// from a folder path, which names another project on another computer, so nothing of them is
/// received, sent or deleted (OV170-428). This is the only place that decides it.
#[must_use]
pub fn is_shared_collection(collection_id: &str) -> bool {
    collection_id == USER_ROOT_COLLECTION_ID
}

/// [`is_shared_collection`] for a portable path.
#[must_use]
pub fn is_shared_path(path: &str) -> bool {
    path.strip_prefix(".hive/portable/collections/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(collection, _)| is_shared_collection(collection))
}

/// One canonical file as the cloud stores it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudItem {
    /// Portable path, the same form a `.hivekb` bundle uses.
    pub path: String,
    /// Owning logical collection.
    pub collection_id: String,
    /// Canonical text; empty for a deletion marker.
    pub content: String,
    /// `sha256:` digest of `content`.
    pub sha256: String,
    /// Number the cloud assigned to this change. Never zero.
    pub version: u64,
    /// The file was deleted; the marker keeps the version.
    pub deleted: bool,
}

/// What both sides last agreed on for one path.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudBase {
    /// Cloud version of the agreed content.
    pub version: u64,
    /// Digest of the agreed content; absent when both sides agreed on a deletion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl From<&CloudItem> for CloudBase {
    fn from(item: &CloudItem) -> Self {
        Self {
            version: item.version,
            sha256: (!item.deleted).then(|| item.sha256.clone()),
        }
    }
}

/// Why a path needs the user.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudConflictKind {
    /// Both sides changed the content in different ways.
    BothChanged,
    /// Changed or kept here, deleted in the cloud.
    DeletedInCloud,
    /// Deleted here, changed in the cloud.
    DeletedHere,
    /// The same claim is active in another collection here.
    ClaimElsewhere,
    /// A page is active on one side and suppressed on the other.
    SuppressedPage,
}

/// An open conflict with the cloud side, so an answer needs no second download.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudConflict {
    /// Reason shown to the user.
    pub kind: CloudConflictKind,
    /// The cloud side at the time of the conflict.
    pub cloud: CloudItem,
}

/// Whether a saved conflict is only a received mark that waits for the fact that replaces the
/// marked one. Nothing is asked about it. It reuses a kind that never occurs for a claim, so
/// an older Hive still reads the state.
#[must_use]
pub fn is_held_mark(path: &str, conflict: &CloudConflict) -> bool {
    conflict.kind == CloudConflictKind::SuppressedPage && path.contains("/Claims/")
}

/// Saved sync state of one computer. It is disposable: without it the next sync compares all.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudState {
    /// Contract version.
    pub schema_version: u32,
    /// Highest cloud version already compared.
    pub last_version: u64,
    /// Agreed content by portable path.
    #[serde(default)]
    pub base: BTreeMap<String, CloudBase>,
    /// Open conflicts by portable path.
    #[serde(default)]
    pub conflicts: BTreeMap<String, CloudConflict>,
    /// Paths that exist only here and wait for, or got, the answer "keep only here".
    #[serde(default)]
    pub held: BTreeSet<String>,
    /// Cloud changes skipped because this computer cannot see the destination now.
    #[serde(default)]
    pub deferred: BTreeSet<String>,
    /// Collections whose record the cloud already has.
    #[serde(default)]
    pub collections: BTreeSet<String>,
    /// Collections that name another project here than in the cloud; their files never mix.
    #[serde(default)]
    pub divergent: BTreeSet<String>,
}

impl Default for CloudState {
    fn default() -> Self {
        Self {
            schema_version: CLOUD_STATE_SCHEMA_VERSION,
            last_version: 0,
            base: BTreeMap::new(),
            conflicts: BTreeMap::new(),
            held: BTreeSet::new(),
            deferred: BTreeSet::new(),
            collections: BTreeSet::new(),
            divergent: BTreeSet::new(),
        }
    }
}

/// The user's answer for one conflict or held path.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudDecision {
    /// This computer's side wins and goes to the cloud.
    KeepLocal,
    /// The cloud side wins; a path the cloud does not have is removed here.
    UseCloud,
    /// Keep the text of both sides in one page. Only pages changed on both sides can do this;
    /// for anything else the conflict stays open.
    KeepBoth,
}

/// Choices that apply to a whole run.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CloudPolicy {
    /// Use the cloud side when both sides have different content (joining an older computer).
    pub prefer_cloud: bool,
    /// Do not upload paths the cloud never had; list them for the user instead.
    pub hold_local_only: bool,
    /// The user confirmed an unusually large deletion.
    pub allow_mass_delete: bool,
}

/// One decision for one path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudStep {
    /// Nothing changed.
    Settled,
    /// Both sides already hold the same content; only the base moves.
    Record,
    /// Send this computer's content.
    Upload {
        /// Cloud version the upload replaces; zero for a new path.
        base_version: u64,
    },
    /// Write the cloud content here.
    Download,
    /// Delete the file here.
    DeleteLocal,
    /// Put a deletion marker in the cloud.
    DeleteCloud {
        /// Cloud version the deletion replaces.
        base_version: u64,
    },
    /// Both sides changed: the content decides between a merge and a conflict.
    Merge {
        /// Cloud version a merged upload replaces.
        base_version: u64,
    },
    /// The user must choose.
    Conflict(CloudConflictKind),
    /// Exists only here and waits for the user.
    Hold,
    /// This computer cannot see the destination now, so nothing may be concluded.
    Skip,
}

/// Inputs of one comparison.
pub struct CloudPlanInput<'a> {
    /// Digest of every visible canonical file by portable path.
    pub local: &'a BTreeMap<String, String>,
    /// Whether absence of a path here means nothing (folder missing, file excluded).
    pub unobserved: &'a dyn Fn(&str) -> bool,
    /// Saved state.
    pub state: &'a CloudState,
    /// Every cloud change after [`CloudState::last_version`], or all of them.
    pub pulled: &'a [CloudItem],
    /// Answers of the user by portable path.
    pub decisions: &'a BTreeMap<String, CloudDecision>,
    /// Choices for the whole run.
    pub policy: CloudPolicy,
}

/// Steps of one comparison with the cloud side they were decided on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloudPlan {
    /// One step per known path.
    pub steps: BTreeMap<String, CloudStep>,
    /// Cloud side of every path that is not simply unchanged since the base.
    pub cloud: BTreeMap<String, CloudItem>,
    /// Version to continue from after this run.
    pub last_version: u64,
}

/// Compare the three sides of every known path.
#[must_use]
pub fn plan_cloud(input: &CloudPlanInput<'_>) -> CloudPlan {
    let mut cloud = input
        .state
        .conflicts
        .iter()
        .map(|(path, conflict)| (path.clone(), conflict.cloud.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut last_version = input.state.last_version;
    for item in input.pulled {
        last_version = last_version.max(item.version);
        if cloud
            .get(&item.path)
            .is_none_or(|known| known.version < item.version)
        {
            cloud.insert(item.path.clone(), item.clone());
        }
    }
    let paths = input
        .local
        .keys()
        .chain(input.state.base.keys())
        .chain(cloud.keys())
        // A held path this run cannot look at must still get its step, or the answer is lost.
        .chain(input.state.held.iter())
        .cloned()
        .collect::<BTreeSet<_>>();
    let steps = paths
        .into_iter()
        .map(|path| {
            let step = if (input.unobserved)(&path) {
                CloudStep::Skip
            } else {
                let sides = Sides {
                    local: input.local.get(&path).map(String::as_str),
                    base: input.state.base.get(&path),
                    cloud: cloud.get(&path),
                };
                let hold = input.policy.hold_local_only || input.state.held.contains(&path);
                sides.answered(
                    sides.decide(hold),
                    input.state.conflicts.contains_key(&path),
                    input.decisions.get(&path).copied(),
                )
            };
            (path, step)
        })
        .collect();
    CloudPlan {
        steps,
        cloud,
        last_version,
    }
}

struct Sides<'a> {
    local: Option<&'a str>,
    base: Option<&'a CloudBase>,
    cloud: Option<&'a CloudItem>,
}

impl Sides<'_> {
    fn cloud_version(&self) -> u64 {
        self.cloud
            .map_or_else(|| self.base.map_or(0, |base| base.version), |c| c.version)
    }

    fn cloud_digest(&self) -> Option<&str> {
        match self.cloud {
            Some(item) => (!item.deleted).then_some(item.sha256.as_str()),
            None => self.base.and_then(|base| base.sha256.as_deref()),
        }
    }

    fn decide(&self, hold: bool) -> CloudStep {
        let version = self.cloud_version();
        let cloud = self.cloud_digest();
        let cloud_changed = version != self.base.map_or(0, |base| base.version);
        let local_changed = self.local != self.base.and_then(|base| base.sha256.as_deref());
        if self.local == cloud {
            return if cloud_changed {
                CloudStep::Record
            } else {
                CloudStep::Settled
            };
        }
        match (local_changed, cloud_changed) {
            (false, _) if cloud.is_some() => CloudStep::Download,
            (false, _) => CloudStep::DeleteLocal,
            (true, false) if self.local.is_none() => CloudStep::DeleteCloud {
                base_version: version,
            },
            (true, false) if version == 0 && hold => CloudStep::Hold,
            (true, false) => CloudStep::Upload {
                base_version: version,
            },
            (true, true) if self.local.is_none() => {
                CloudStep::Conflict(CloudConflictKind::DeletedHere)
            }
            (true, true) if cloud.is_none() => {
                CloudStep::Conflict(CloudConflictKind::DeletedInCloud)
            }
            (true, true) => CloudStep::Merge {
                base_version: version,
            },
        }
    }

    /// Apply an answer, but only where the comparison really needs one. `asked` marks a saved
    /// conflict: some of them look like a plain download and only fail when it is applied.
    fn answered(&self, step: CloudStep, asked: bool, decision: Option<CloudDecision>) -> CloudStep {
        let open = matches!(
            step,
            CloudStep::Merge { .. } | CloudStep::Conflict(_) | CloudStep::Hold
        ) || (asked && step == CloudStep::Download);
        if !open {
            return step;
        }
        let base_version = self.cloud_version();
        match decision {
            None | Some(CloudDecision::KeepBoth) => step,
            Some(CloudDecision::KeepLocal) if self.local.is_some() => {
                CloudStep::Upload { base_version }
            }
            Some(CloudDecision::KeepLocal) => CloudStep::DeleteCloud { base_version },
            Some(CloudDecision::UseCloud) if self.cloud_digest().is_some() => CloudStep::Download,
            Some(CloudDecision::UseCloud) => CloudStep::DeleteLocal,
        }
    }
}

impl CloudPlan {
    /// Whether the plan deletes unusually much on either side.
    #[must_use]
    pub fn is_mass_delete(&self, local_count: usize, state: &CloudState) -> bool {
        let count = |wanted: fn(&CloudStep) -> bool| {
            self.steps.values().filter(|step| wanted(step)).count()
        };
        // Old bases of projects stay; counting them would hide a mass deletion.
        let cloud_count = state
            .base
            .iter()
            .filter(|(path, base)| is_shared_path(path) && base.sha256.is_some())
            .count();
        let unusual = |deleted: usize, total: usize| {
            deleted > MASS_DELETE_MIN && deleted.saturating_mul(MASS_DELETE_SHARE) > total
        };
        unusual(
            count(|step| matches!(step, CloudStep::DeleteLocal)),
            local_count,
        ) || unusual(
            count(|step| matches!(step, CloudStep::DeleteCloud { .. })),
            cloud_count,
        )
    }

    /// State to save after the local steps succeeded.
    ///
    /// Every compared cloud change becomes the base, also for uploads that are still to be
    /// sent: an upload that fails is then simply found again by the next comparison.
    #[must_use]
    pub fn next_state(&self, state: &CloudState) -> CloudState {
        let mut next = CloudState {
            last_version: self.last_version,
            conflicts: BTreeMap::new(),
            held: BTreeSet::new(),
            deferred: BTreeSet::new(),
            ..state.clone()
        };
        for (path, step) in &self.steps {
            let cloud = self.cloud.get(path);
            match step {
                CloudStep::Skip => {
                    // Losing this would send the path after a run that could not look at it.
                    if state.held.contains(path) {
                        next.held.insert(path.clone());
                    }
                    if let Some(conflict) = state.conflicts.get(path) {
                        next.conflicts.insert(path.clone(), conflict.clone());
                    }
                    if cloud.is_some() || state.deferred.contains(path) {
                        next.deferred.insert(path.clone());
                    }
                }
                CloudStep::Conflict(kind) => {
                    if let Some(cloud) = cloud {
                        next.conflicts.insert(
                            path.clone(),
                            CloudConflict {
                                kind: *kind,
                                cloud: cloud.clone(),
                            },
                        );
                    }
                }
                CloudStep::Hold => {
                    next.held.insert(path.clone());
                }
                _ => {
                    if let Some(cloud) = cloud {
                        next.base.insert(path.clone(), CloudBase::from(cloud));
                    }
                }
            }
        }
        next
    }
}

impl CloudState {
    /// Remember an upload the cloud accepted, and save the state again.
    ///
    /// Without this the next edit here would look like a change on both sides.
    pub fn record_upload(&mut self, path: &str, version: u64, sha256: Option<&str>) {
        self.base.insert(
            path.to_owned(),
            CloudBase {
                version,
                sha256: sha256.map(str::to_owned),
            },
        );
    }

    /// Compare everything again next time, keeping what both sides agreed on.
    ///
    /// Use this when the cloud refuses an upload although nothing newer was pulled.
    pub fn compare_all(&mut self) {
        self.last_version = 0;
    }

    /// Version to ask the cloud from: all changes when a skipped path became visible again.
    #[must_use]
    pub fn pull_from(&self, unobserved: &dyn Fn(&str) -> bool) -> u64 {
        if self.deferred.iter().any(|path| !unobserved(path)) {
            0
        } else {
            self.last_version
        }
    }
}

#[cfg(test)]
mod tests;
