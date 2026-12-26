//! The boundary between Hive and one cloud database, and the loops that send and receive.

use hive_wiki::bundle_store::cloud_apply::CloudUpload;
use hive_wiki::cloud_sync::{CloudItem, CloudState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Structure version this Hive installs and understands.
pub(crate) const CLOUD_SCHEMA_VERSION: u32 = 1;
/// Most changes in one request; the database refuses more.
pub(crate) const MAX_BATCH_ITEMS: usize = 500;
/// Text bytes after which a batch is closed. One larger file still travels alone.
pub(crate) const MAX_BATCH_BYTES: usize = 8 * 1024 * 1024;

/// Why a cloud call failed. It never carries a key, an address or a response body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CloudError {
    /// The stored key is malformed or was refused.
    Unauthorized,
    /// Too many requests; the wait in seconds when the service named one.
    RateLimited(Option<u64>),
    /// The project is asleep and its owner must wake it.
    Paused,
    /// The signed-in account has no such project any more (OV170-358).
    ProjectGone,
    /// The service restricted the project, for example after a free limit.
    Restricted,
    /// The service answered with another error status.
    Service(u16),
    /// The database refused the call for another reason.
    Database,
    TimedOut,
    Offline,
    /// The server certificate could not be trusted.
    Untrusted,
    /// The service pointed to another address, which Hive never follows.
    Redirected,
    TooLarge,
    /// The Hive tables or functions are missing.
    NotInstalled,
    InvalidResponse,
    /// The database needs a newer Hive.
    UpdateRequired,
    /// The project identifier has the wrong form.
    InvalidTarget,
    /// The database turns this computer away, most likely because its internet address is not
    /// on the list. `mongodb_access` finds out.
    AddressNotAllowed,
    /// The separate MongoDB program is not on this computer.
    ProgramMissing,
    /// The file is there, but it is not the program that belongs to this Hive.
    ProgramChanged,
    /// This build of Hive knows no MongoDB program, for example a developer build.
    ProgramUnavailable,
    /// The program could not be stored or started, or it ended early.
    ProgramFailed,
}

impl CloudError {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Unauthorized => "hive.cloud-unauthorized",
            Self::RateLimited(_) => "hive.cloud-rate-limited",
            Self::Paused => "hive.cloud-paused",
            Self::ProjectGone => "hive.cloud-project-gone",
            Self::Restricted => "hive.cloud-restricted",
            Self::Service(_) => "hive.cloud-service-error",
            Self::Database => "hive.cloud-database-error",
            Self::TimedOut => "hive.cloud-timed-out",
            Self::Offline => "hive.cloud-offline",
            Self::Untrusted => "hive.cloud-untrusted",
            Self::Redirected => "hive.cloud-redirected",
            Self::TooLarge => "hive.cloud-too-large",
            Self::NotInstalled => "hive.cloud-not-installed",
            Self::InvalidResponse => "hive.cloud-invalid-response",
            Self::UpdateRequired => "hive.cloud-update-required",
            Self::InvalidTarget => "hive.cloud-invalid-target",
            Self::AddressNotAllowed => "hive.cloud-address-not-allowed",
            Self::ProgramMissing => "hive.cloud-program-missing",
            Self::ProgramChanged => "hive.cloud-program-changed",
            Self::ProgramUnavailable => "hive.cloud-program-unavailable",
            Self::ProgramFailed => "hive.cloud-program-failed",
        }
    }
}

/// What the database says about itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CloudProbe {
    pub(crate) schema_version: u32,
    /// Oldest structure version a client must understand.
    pub(crate) min_client_schema: u32,
    pub(crate) last_version: u64,
    /// Size of the whole database, for the free limit check.
    pub(crate) database_bytes: u64,
}

impl CloudProbe {
    /// Refuse to read or write a database that needs a newer Hive.
    pub(crate) const fn ensure_supported(self) -> Result<Self, CloudError> {
        if self.min_client_schema > CLOUD_SCHEMA_VERSION {
            Err(CloudError::UpdateRequired)
        } else {
            Ok(self)
        }
    }
}

/// What a person needs to recognize one cloud copy among several.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(crate) struct CloudContents {
    /// Facts and pages that are not deleted.
    pub(crate) knowledge: u64,
    pub(crate) last_sync_on: Option<String>,
}

/// One computer that uses the cloud copy. It has no name of its own: `os` and `number` make
/// the one people see.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Computer {
    /// Random; names the database user of the computer.
    #[allow(clippy::struct_field_names)] // The name every part of the cloud copy uses.
    pub(crate) computer_id: String,
    /// `windows`, `macos`, `linux` or `other`.
    pub(crate) os: String,
    pub(crate) number: u32,
    pub(crate) last_sync_on: String,
}

/// The cloud's answer for one sent change, in the order the changes were sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PushOutcome {
    Stored(u64),
    /// Another computer changed the path first. Nothing was stored for it.
    Conflict,
}

/// One cloud database. Providers differ only behind these calls.
pub(crate) trait CloudStore {
    fn probe(&mut self) -> Result<CloudProbe, CloudError>;
    /// Send one batch in one transaction. The result has one entry per item, in order.
    fn push(&mut self, items: &[CloudUpload]) -> Result<Vec<PushOutcome>, CloudError>;
    /// Changes above `since` in rising version order; empty when there are none left.
    fn pull(&mut self, since: u64) -> Result<Vec<CloudItem>, CloudError>;
    /// Note that this computer synced on `day` and return every computer in the order they
    /// joined. `NotInstalled` when the tables come from a Hive that kept no such list.
    fn seen(&mut self, os: &str, day: &str) -> Result<Vec<Computer>, CloudError>;
    /// Take another computer off the list. This does not end its access.
    fn forget(&mut self, computer_id: &str) -> Result<(), CloudError>;
    /// Only a service whose key can be read before connecting answers this.
    fn contents(&mut self) -> Result<CloudContents, CloudError> {
        Err(CloudError::NotInstalled)
    }
}

/// Read every change above `since`.
pub(crate) fn pull_all(
    store: &mut dyn CloudStore,
    mut since: u64,
) -> Result<Vec<CloudItem>, CloudError> {
    let mut items: Vec<CloudItem> = Vec::new();
    loop {
        let page = store.pull(since)?;
        for item in &page {
            if item.version <= since {
                return Err(CloudError::InvalidResponse);
            }
            since = item.version;
        }
        if page.is_empty() {
            break;
        }
        items.extend(page);
    }
    // A path changed between two pages appears in both; only its newest state counts.
    let mut seen = BTreeSet::new();
    items.reverse();
    items.retain(|item| seen.insert(item.path.clone()));
    items.reverse();
    Ok(items)
}

/// What was sent before the work ended.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PushReport {
    pub(crate) stored: usize,
    pub(crate) conflicts: Vec<String>,
}

/// Send `uploads` in batches and record every stored change in `state`.
///
/// `save` runs after each batch, so a later failure keeps what the cloud already accepted.
pub(crate) fn push_all<E: From<CloudError>>(
    store: &mut dyn CloudStore,
    uploads: &[CloudUpload],
    state: &mut CloudState,
    mut save: impl FnMut(&CloudState) -> Result<(), E>,
) -> Result<PushReport, E> {
    let mut report = PushReport::default();
    for batch in batches(uploads) {
        let outcomes = store.push(batch)?;
        if outcomes.len() != batch.len() {
            return Err(CloudError::InvalidResponse.into());
        }
        for (upload, outcome) in batch.iter().zip(outcomes) {
            match outcome {
                PushOutcome::Stored(version) => {
                    upload.accepted(state, version);
                    report.stored += 1;
                }
                PushOutcome::Conflict => report.conflicts.push(upload.path.clone()),
            }
        }
        save(state)?;
    }
    Ok(report)
}

fn batches(uploads: &[CloudUpload]) -> impl Iterator<Item = &[CloudUpload]> {
    let mut rest = uploads;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut bytes = 0;
        let fitting = rest
            .iter()
            .take(MAX_BATCH_ITEMS)
            .take_while(|upload| {
                bytes += upload.content.len();
                bytes <= MAX_BATCH_BYTES
            })
            .count();
        let (batch, left) = rest.split_at(fitting.max(1));
        rest = left;
        Some(batch)
    })
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
