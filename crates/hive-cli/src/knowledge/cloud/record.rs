//! What this computer remembers about its cloud connection (OV170-274).
//!
//! `connecting.json` holds the steps of a connection in progress, so `connect` goes on where it
//! stopped. `connection.json` holds the finished one and `state.json` the last comparison.
//! `computers.json` is the list of computers of the last sync and `setup.json` the answer to
//! the first setup question about other computers (OV170-281). `settings.json` holds the shared
//! settings as of the last sync (OV170-283).
//! `projects.json` is what this computer knows about its own project folders (OV170-428). It
//! stays after a disconnect, and an older Hive neither reads nor changes it. `recorded-here`
//! names the claims this computer recorded itself, one per line.
//! None of them holds a key, a password or the name of this computer.

use super::cost::CloudProvider;
use super::settings::SettingsState;
use super::store::Computer;
use crate::knowledge::optimize_apply::write_json;
use crate::user_setup::CloudWikiPreferences;
use hive_wiki::cloud_sync::{CloudItem, CloudState};
use hive_wiki::project_link::{ConfirmedProject, ProjectEvidence, SavedLinks};
use hive_wiki::WikiError;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FOLDER: &str = ".hive/runtime/cloud";
const CONNECTION: &str = "connection.json";
const CONNECTING: &str = "connecting.json";
const STATE: &str = "state.json";
const COMPUTERS: &str = "computers.json";
const SETUP: &str = "setup.json";
const LOCK: &str = "work.lock";
const AUTO: &str = "auto.json";
const SETTINGS: &str = "settings.json";
const PROJECTS: &str = "projects.json";
const RECORDED: &str = "recorded-here";
/// Its presence turns the automatic sync off, so a damaged record never turns it on again.
const AUTO_OFF: &str = "auto-off";
const REQUEST: &str = "sync-requested";
const SCHEMA_VERSION: u32 = 1;

/// What the user read on the Supabase organization page. The Supabase CLI does not tell.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum PlanPage {
    Free,
    ProSpendCap,
    /// Team or Enterprise.
    Team,
    Unknown,
}

/// The user's answer about MongoDB's list of internet addresses.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum AddressAnswer {
    /// Hive may add the address of this computer whenever it changes.
    Always,
    ThisPlace,
    SevenDays,
}

/// How knowledge that is here already meets the cloud copy in the first sync.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum MergeAnswer {
    /// Different content follows the cloud; the content of this computer is backed up first.
    Cloud,
    /// Every difference stays a conflict for the user, and this computer keeps its content.
    OneByOne,
}

/// The answer to "Do you use Hive on another computer?" and, when it is yes, the service.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum JoinAnswer {
    /// There is no other computer.
    First,
    /// There is one, but this computer keeps its own knowledge.
    Separate,
    Neon,
    Mongodb,
    Supabase,
    /// The user does not remember the service.
    Unsure,
}

impl JoinAnswer {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Separate => "separate",
            Self::Neon => "neon",
            Self::Mongodb => "mongodb",
            Self::Supabase => "supabase",
            Self::Unsure => "unsure",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        serde_json::from_value(value.into()).ok()
    }

    /// Whether the user wants the knowledge of the other computer here.
    pub(crate) const fn joins(self) -> bool {
        !matches!(self, Self::First | Self::Separate)
    }
}

impl From<CloudProvider> for JoinAnswer {
    fn from(provider: CloudProvider) -> Self {
        match provider {
            CloudProvider::Neon => Self::Neon,
            CloudProvider::Mongodb => Self::Mongodb,
            CloudProvider::Supabase => Self::Supabase,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)] // Each one is a separate answer or step.
pub(super) struct Connection {
    pub(super) schema_version: u32,
    pub(super) provider: CloudProvider,
    /// Random; names the database user of this computer.
    pub(super) computer_id: String,
    #[serde(default)]
    pub(super) organization: Option<String>,
    #[serde(default)]
    pub(super) region: Option<String>,
    /// The project in the cloud, once it is known.
    #[serde(default)]
    pub(super) project: Option<String>,
    /// The user saw the confirmation screen and agreed.
    #[serde(default)]
    pub(super) confirmed: bool,
    /// Hive asked the service to create the project, or the user chose an existing one, so
    /// Hive may install its tables there.
    #[serde(default)]
    pub(super) own_project: bool,
    #[serde(default)]
    pub(super) plan_page: Option<PlanPage>,
    #[serde(default)]
    pub(super) address: Option<AddressAnswer>,
    /// The user agreed to a key file on a Linux computer without a credential store.
    #[serde(default)]
    pub(super) key_file: bool,
    /// Last day the plan was looked up, whatever the answer.
    #[serde(default)]
    pub(super) plan_checked_on: Option<String>,
    /// Last day the plan allowed sync.
    #[serde(default)]
    pub(super) plan_allowed_on: Option<String>,
    #[serde(default)]
    pub(super) last_sync_on: Option<String>,
    /// Changes that could not be sent in the last run.
    #[serde(default)]
    pub(super) waiting: usize,
    #[serde(default)]
    pub(super) used_bytes: Option<u64>,
    /// Set until the first sync with a copy that holds knowledge already is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) merge: Option<MergeAnswer>,
    /// The user has not said yet what happens to knowledge only this computer has.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) local_only_open: bool,
    /// Supabase only: the computer for whose removal the user replaced the shared key, once
    /// the service refused the old one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) key_replaced_for: Option<String>,
    /// Supabase only: the day this computer found its key refused and took the new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) key_changed_on: Option<String>,
    /// Supabase only: the project still has the database password that was visible as a command
    /// argument while Hive created it (OV170-358). Never the password itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) password_was_visible: bool,
}

impl Connection {
    pub(super) fn new(provider: CloudProvider) -> Result<Self, WikiError> {
        let mut random = [0_u8; 8];
        getrandom::fill(&mut random)
            .map_err(|_| WikiError::Io("cannot create a random identifier".to_owned()))?;
        let computer_id = random.iter().fold(String::new(), |mut text, byte| {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
            text
        });
        Ok(Self {
            schema_version: SCHEMA_VERSION,
            provider,
            computer_id,
            organization: None,
            region: None,
            project: None,
            confirmed: false,
            own_project: false,
            plan_page: None,
            address: None,
            key_file: false,
            plan_checked_on: None,
            plan_allowed_on: None,
            last_sync_on: None,
            waiting: 0,
            used_bytes: None,
            merge: None,
            local_only_open: false,
            key_replaced_for: None,
            key_changed_on: None,
            password_was_visible: false,
        })
    }

    /// Whether this record belongs to the database the settings name.
    pub(super) fn is_for(&self, saved: &CloudWikiPreferences) -> bool {
        self.provider == saved.provider && self.project.as_deref() == Some(saved.target.as_str())
    }
}

/// The comparison state of one database. For another database it counts as absent, so changing
/// the service always starts with a full comparison.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedState {
    provider: CloudProvider,
    target: String,
    state: CloudState,
}

/// Where a claim was recorded, as far as there is proof. Without proof it is unknown, and then no
/// project ever loses it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Origin {
    Here,
    /// Another computer sent it over the present cloud.
    Elsewhere,
}

/// What proves the origin of claims.
#[derive(Default)]
pub(super) struct Origins {
    recorded: BTreeSet<String>,
    received: BTreeMap<String, BTreeSet<String>>,
    cloud: String,
}

impl Origins {
    /// `None`: unknown. Also a claim with proof for both, such as one that two computers changed.
    pub(super) fn of(&self, claim: &str) -> Option<Origin> {
        let received = || self.received.values().any(|claims| claims.contains(claim));
        if self.recorded.contains(claim) {
            return (!received()).then_some(Origin::Here);
        }
        let known = self.received.get(&self.cloud);
        known
            .is_some_and(|claims| claims.contains(claim))
            .then_some(Origin::Elsewhere)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct ProjectNotes {
    /// The name of this computer in the collection records, and the ones it had before.
    #[serde(default)]
    pub(super) member: String,
    #[serde(default)]
    pub(super) earlier: BTreeSet<String>,
    /// The connections of each cloud that is not in use now.
    #[serde(default)]
    pub(super) links: SavedLinks,
    #[serde(default)]
    clouds: BTreeMap<String, ProjectsOfCloud>,
}

/// What belongs to one database: another one can use the same names for other projects.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct ProjectsOfCloud {
    /// The state these records belong to. An older Hive moves on without them.
    #[serde(default)]
    last_version: u64,
    #[serde(default)]
    records: BTreeMap<String, CloudItem>,
    #[serde(default)]
    waiting: BTreeSet<String>,
    #[serde(default)]
    confirmed: BTreeMap<String, ConfirmedProject>,
    /// What identified a careful folder when it last belonged to its project.
    #[serde(default)]
    seen: BTreeMap<String, ProjectEvidence>,
    /// Claims that arrived from other computers.
    #[serde(default)]
    received: BTreeSet<String>,
}

/// One database of one service, as a digest.
pub(super) fn cloud_mark(saved: &CloudWikiPreferences) -> String {
    let place = format!("hive-cloud\0{}\0{}", saved.provider.as_str(), saved.target);
    hive_core::sha256_digest(place.as_bytes())["sha256:".len()..].to_owned()
}

impl ProjectNotes {
    fn cloud(&self, saved: &CloudWikiPreferences) -> Option<&ProjectsOfCloud> {
        self.clouds.get(&cloud_mark(saved))
    }

    fn cloud_mut(&mut self, saved: &CloudWikiPreferences) -> &mut ProjectsOfCloud {
        self.clouds.entry(cloud_mark(saved)).or_default()
    }

    /// Collections of this database that were confirmed for a folder here.
    pub(super) fn confirmed(
        &self,
        saved: &CloudWikiPreferences,
    ) -> BTreeMap<String, ConfirmedProject> {
        self.cloud(saved)
            .map_or_else(BTreeMap::new, |known| known.confirmed.clone())
    }

    pub(super) fn seen(&self, saved: &CloudWikiPreferences) -> BTreeMap<String, ProjectEvidence> {
        self.cloud(saved)
            .map_or_else(BTreeMap::new, |known| known.seen.clone())
    }

    pub(super) fn see(
        &mut self,
        saved: &CloudWikiPreferences,
        seen: &BTreeMap<String, ProjectEvidence>,
    ) {
        self.cloud_mut(saved).seen.clone_from(seen);
    }

    pub(super) fn confirm(
        &mut self,
        saved: &CloudWikiPreferences,
        collection: &str,
        answer: Option<ConfirmedProject>,
    ) {
        let known = &mut self.cloud_mut(saved).confirmed;
        match answer {
            Some(answer) => known.insert(collection.to_owned(), answer),
            None => known.remove(collection),
        };
    }
}

#[derive(Deserialize, Serialize)]
struct SavedComputers {
    provider: CloudProvider,
    target: String,
    computers: Vec<Computer>,
}

#[derive(Deserialize, Serialize)]
struct SavedSettings {
    provider: CloudProvider,
    target: String,
    state: SettingsState,
}

#[derive(Deserialize, Serialize)]
struct SavedSetup {
    schema_version: u32,
    other_computer: JoinAnswer,
}

/// What the automatic sync has to tell the user (OV170-275).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Auto {
    /// By result code.
    #[serde(default)]
    pub(super) problems: BTreeMap<String, Problem>,
    /// Open questions with the day they were last mentioned.
    #[serde(default)]
    pub(super) questions: BTreeMap<String, Option<String>>,
    /// Claims from the cloud that share their key with a claim of this computer.
    #[serde(default)]
    pub(super) arrived: BTreeSet<String>,
    /// Settings another computer changed, which wait for the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) settings: Option<SettingsNews>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SettingsNews {
    /// Another list of differences has another one.
    pub(super) id: String,
    pub(super) count: usize,
    pub(super) told_on: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Problem {
    pub(super) text: String,
    pub(super) told_on: Option<String>,
    /// The last sync did not have it any more.
    pub(super) over: bool,
}

impl Problem {
    pub(super) fn is_new(&self) -> bool {
        !self.over && self.told_on.is_none()
    }
}

/// The right to work with the cloud, given back on drop.
///
/// Closing the file is not enough: a program that another thread starts at that moment holds a
/// copy of the open file until it runs, and on Linux and macOS the copy keeps the lock. Unlocking
/// releases it for every copy.
#[derive(Debug)]
pub(super) struct WorkLock(fs::File);

impl Drop for WorkLock {
    fn drop(&mut self) {
        // The system releases the lock when the last copy closes.
        let _ = self.0.unlock();
    }
}

/// The files of one user root.
#[derive(Clone, Debug)]
pub(super) struct Records {
    folder: PathBuf,
}

impl Records {
    pub(super) fn new(user_root: &Path) -> Self {
        Self {
            folder: user_root.join(FOLDER),
        }
    }

    /// Held for a whole command, so two sessions never connect or sync at once. `None` when
    /// another command holds it. The system releases it when the process ends.
    pub(super) fn lock(&self) -> Result<Option<WorkLock>, WikiError> {
        let problem = |error: std::io::Error| WikiError::Io(format!("cloud lock: {error}"));
        fs::create_dir_all(&self.folder).map_err(problem)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.folder.join(LOCK))
            .map_err(problem)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(WorkLock(file))),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(problem(error)),
        }
    }

    /// Like `lock`, but waits up to `limit` for a command that is about to finish.
    pub(super) fn lock_within(&self, limit: Duration) -> Result<Option<WorkLock>, WikiError> {
        let started = Instant::now();
        loop {
            let lock = self.lock()?;
            if lock.is_some() || started.elapsed() >= limit {
                return Ok(lock);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A missing or damaged record counts as absent: connecting again repairs it.
    fn read<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_slice(&fs::read(self.folder.join(name)).ok()?).ok()
    }

    fn remove(&self, name: &str) -> Result<(), WikiError> {
        match fs::remove_file(self.folder.join(name)) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(WikiError::Io(format!("cannot remove {name}: {error}")))
            }
            _ => Ok(()),
        }
    }

    fn connection_file(&self, name: &str) -> Option<Connection> {
        self.read::<Connection>(name)
            .filter(|record| record.schema_version == SCHEMA_VERSION)
    }

    pub(super) fn connection(&self) -> Option<Connection> {
        self.connection_file(CONNECTION)
    }

    pub(super) fn save_connection(&self, connection: &Connection) -> Result<(), WikiError> {
        write_json(
            &self.folder.join(CONNECTION),
            connection,
            "cloud connection",
        )
    }

    pub(super) fn connecting(&self) -> Option<Connection> {
        self.connection_file(CONNECTING)
    }

    pub(super) fn save_connecting(&self, connection: &Connection) -> Result<(), WikiError> {
        write_json(
            &self.folder.join(CONNECTING),
            connection,
            "cloud connection",
        )
    }

    pub(super) fn end_connecting(&self) -> Result<(), WikiError> {
        self.remove(CONNECTING)
    }

    pub(super) fn state(&self, saved: &CloudWikiPreferences) -> CloudState {
        self.read::<SavedState>(STATE)
            .filter(|state| state.provider == saved.provider && state.target == saved.target)
            .map_or_else(CloudState::default, |state| {
                let mut state = state.state;
                let notes = self.projects();
                if let Some(known) = notes
                    .cloud(saved)
                    .filter(|known| known.last_version == state.last_version)
                {
                    state.records.clone_from(&known.records);
                    state.waiting.clone_from(&known.waiting);
                }
                state
            })
    }

    pub(super) fn projects(&self) -> ProjectNotes {
        self.read(PROJECTS).unwrap_or_default()
    }

    pub(super) fn save_projects(&self, notes: &ProjectNotes) -> Result<(), WikiError> {
        write_json(&self.folder.join(PROJECTS), notes, "cloud projects")
    }

    /// Remember that this computer recorded these claims itself. Only added to, so two sessions
    /// never undo each other.
    pub(super) fn note_recorded<'a>(
        &self,
        claims: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), WikiError> {
        let mut text = String::new();
        for claim in claims {
            text.push_str(claim);
            text.push('\n');
        }
        if text.is_empty() {
            return Ok(());
        }
        let problem = |error: std::io::Error| WikiError::Io(format!("cannot note claims: {error}"));
        fs::create_dir_all(&self.folder).map_err(problem)?;
        let mut options = fs::OpenOptions::new();
        let file = options.create(true).append(true);
        let mut file = file.open(self.folder.join(RECORDED)).map_err(problem)?;
        file.write_all(text.as_bytes()).map_err(problem)
    }

    /// Remember that these claims came from other computers over this cloud (`cloud_mark`).
    pub(super) fn note_received<'a>(
        &self,
        cloud: &str,
        claims: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), WikiError> {
        let mut notes = self.projects();
        let known = notes.clouds.entry(cloud.to_owned()).or_default();
        let before = known.received.len();
        known.received.extend(claims.into_iter().map(str::to_owned));
        if known.received.len() == before {
            return Ok(());
        }
        self.save_projects(&notes)
    }

    pub(super) fn origins(&self, cloud: &str) -> Origins {
        let recorded = fs::read_to_string(self.folder.join(RECORDED)).unwrap_or_default();
        let clouds = self.projects().clouds;
        Origins {
            recorded: recorded.lines().map(str::to_owned).collect(),
            received: clouds
                .into_iter()
                .map(|(cloud, known)| (cloud, known.received))
                .collect(),
            cloud: cloud.to_owned(),
        }
    }

    /// Claims that got another identifier in another collection keep what proves their origin.
    pub(super) fn carry_origins(
        &self,
        cloud: &str,
        renamed: &BTreeMap<String, String>,
    ) -> Result<(), WikiError> {
        let origins = self.origins(cloud);
        let of = |wanted: Origin| {
            let named = renamed.iter();
            named
                .filter(|(old, _)| origins.of(old) == Some(wanted))
                .map(|(_, new)| new.as_str())
                .collect::<Vec<_>>()
        };
        self.note_recorded(of(Origin::Here))?;
        self.note_received(cloud, of(Origin::Elsewhere))
    }

    /// Nobody can tell any more which computer recorded these claims, in no cloud.
    pub(super) fn doubt_origins(
        &self,
        cloud: &str,
        claims: &BTreeSet<String>,
    ) -> Result<(), WikiError> {
        let names = || claims.iter().map(String::as_str);
        self.note_received(cloud, names())?;
        self.note_recorded(names())
    }

    pub(super) fn save_state(
        &self,
        saved: &CloudWikiPreferences,
        state: &CloudState,
    ) -> Result<(), WikiError> {
        let saved = SavedState {
            provider: saved.provider,
            target: saved.target.clone(),
            state: state.clone(),
        };
        write_json(&self.folder.join(STATE), &saved, "cloud state")?;
        let mut notes = self.projects();
        let place = CloudWikiPreferences {
            provider: saved.provider,
            target: saved.target,
        };
        let known = notes.cloud_mut(&place);
        known.last_version = state.last_version;
        known.records.clone_from(&state.records);
        known.waiting.clone_from(&state.waiting);
        self.save_projects(&notes)
    }

    /// Forget what both sides agreed on, not what the user decided to keep only here. The next
    /// sync then compares everything, deletes nothing and asks about differences.
    pub(super) fn compare_again(&self) {
        if let Some(mut saved) = self.read::<SavedState>(STATE) {
            saved.state.compare_all();
            saved.state.base.clear();
            if write_json(&self.folder.join(STATE), &saved, "cloud state").is_err() {
                let _ = self.remove(STATE);
            }
        }
    }

    /// The shared settings of the last sync. `None`: this computer never looked for them.
    pub(super) fn settings(&self, saved: &CloudWikiPreferences) -> Option<SettingsState> {
        self.read::<SavedSettings>(SETTINGS)
            .filter(|known| known.provider == saved.provider && known.target == saved.target)
            .map(|known| known.state)
    }

    pub(super) fn save_settings(
        &self,
        saved: &CloudWikiPreferences,
        state: &SettingsState,
    ) -> Result<(), WikiError> {
        let saved = SavedSettings {
            provider: saved.provider,
            target: saved.target.clone(),
            state: state.clone(),
        };
        write_json(&self.folder.join(SETTINGS), &saved, "shared settings")
    }

    /// Whether a connection was ever finished here. Looks for one file.
    pub(super) fn connected(&self) -> bool {
        self.folder.join(CONNECTION).is_file()
    }

    pub(super) fn auto(&self) -> Auto {
        self.read(AUTO).unwrap_or_default()
    }

    pub(super) fn save_auto(&self, auto: &Auto) -> Result<(), WikiError> {
        write_json(&self.folder.join(AUTO), auto, "cloud notices")
    }

    pub(super) fn auto_off(&self) -> bool {
        self.folder.join(AUTO_OFF).exists()
    }

    pub(super) fn set_auto(&self, on: bool) -> Result<(), WikiError> {
        if on {
            return self.remove(AUTO_OFF);
        }
        fs::write(self.folder.join(AUTO_OFF), b"")
            .map_err(|error| WikiError::Io(format!("cannot turn the automatic sync off: {error}")))
    }

    /// Ask a sync that may be at work for one more round.
    pub(super) fn ask_for_sync(&self) {
        let _ = fs::write(self.folder.join(REQUEST), b"");
    }

    pub(super) fn take_request(&self) {
        let _ = self.remove(REQUEST);
    }

    pub(super) fn sync_requested(&self) -> bool {
        self.folder.join(REQUEST).exists()
    }

    /// The computers of the last sync; empty when unknown.
    pub(super) fn computers(&self, saved: &CloudWikiPreferences) -> Vec<Computer> {
        self.read::<SavedComputers>(COMPUTERS)
            .filter(|list| list.provider == saved.provider && list.target == saved.target)
            .map_or_else(Vec::new, |list| list.computers)
    }

    pub(super) fn save_computers(
        &self,
        saved: &CloudWikiPreferences,
        computers: Vec<Computer>,
    ) -> Result<(), WikiError> {
        let list = SavedComputers {
            provider: saved.provider,
            target: saved.target.clone(),
            computers,
        };
        write_json(&self.folder.join(COMPUTERS), &list, "cloud computers")
    }

    pub(super) fn join_answer(&self) -> Option<JoinAnswer> {
        self.read::<SavedSetup>(SETUP)
            .filter(|saved| saved.schema_version == SCHEMA_VERSION)
            .map(|saved| saved.other_computer)
    }

    pub(super) fn save_join_answer(&self, answer: JoinAnswer) -> Result<(), WikiError> {
        let saved = SavedSetup {
            schema_version: SCHEMA_VERSION,
            other_computer: answer,
        };
        write_json(&self.folder.join(SETUP), &saved, "answer about computers")
    }

    /// Forget everything about the connection on this computer. The answer of the first setup
    /// and what is known about the project folders stay, so nobody is asked twice.
    pub(super) fn clear(&self) -> Result<(), WikiError> {
        for name in [AUTO, AUTO_OFF, REQUEST, SETTINGS] {
            self.remove(name)?;
        }
        let mut notes = self.projects();
        if !notes.clouds.is_empty() {
            for known in notes.clouds.values_mut() {
                known.last_version = 0;
                known.records.clear();
                known.waiting.clear();
            }
            self.save_projects(&notes)?;
        }
        self.remove(STATE)?;
        self.remove(COMPUTERS)?;
        self.remove(CONNECTING)?;
        self.remove(CONNECTION)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_command_releases_the_lock_even_while_a_copy_of_the_file_is_open() {
        let root = tempfile::tempdir().unwrap();
        let records = Records::new(root.path());
        let lock = records.lock().unwrap().unwrap();
        // What a program started by another thread holds for a moment (OV170-331).
        let copy = lock.0.try_clone().unwrap();
        assert!(records.lock().unwrap().is_none());
        drop(lock);
        assert!(records.lock().unwrap().is_some());
        drop(copy);
    }

    #[test]
    fn a_waiting_command_starts_when_the_other_one_ends() {
        let root = tempfile::tempdir().unwrap();
        let records = Records::new(root.path());
        let lock = records.lock().unwrap().unwrap();
        assert!(records.lock_within(Duration::ZERO).unwrap().is_none());
        let waiting = records.clone();
        let other = std::thread::spawn(move || {
            waiting
                .lock_within(Duration::from_mins(1))
                .unwrap()
                .is_some()
        });
        drop(lock);
        assert!(other.join().unwrap());
    }

    #[test]
    fn two_user_roots_never_wait_for_each_other() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let first = Records::new(one.path()).lock().unwrap();
        let second = Records::new(two.path()).lock().unwrap();
        assert!(first.is_some() && second.is_some());
    }
}
