//! Tests SB-11 to SB-14 and SB-21 of OV170-274, and SB-29 to SB-34 of OV170-281: the commands with a made-up outside world. No
//! account, network or credential store is used.

use super::command::{human, run_in, split_join, Command};
use super::cost::{CloudCommand, CloudProvider};
use super::credential::{CredentialError, CredentialName, CredentialStore, Secret};
use super::neon::NeonSurvey;
use super::official_cli::{listed, region, CliFailure, CliSource};
use super::record::{JoinAnswer, Records};
use super::store::{
    CloudContents, CloudError, CloudProbe, CloudStore, Computer as Listing, PushOutcome,
};
use super::world::World;
use crate::knowledge::KnowledgeResult;
use crate::user_setup::shared_settings::{self, AppliedSettings};
use crate::user_setup::{operational_wiki_preferences, CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_apply::CloudUpload;
use hive_wiki::cloud_sync::CloudItem;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

pub(super) const TODAY: &str = "2026-12-25";
const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\nwork_style: entrust\n";
/// Parts of every secret the made-up services hand out.
const SECRETS: [&str; 4] = ["owner-secret", "sb_secret_", "Hv7-", "computer-secret"];

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // Each one is a separate state of the database.
pub(super) struct Database {
    pub(super) installed: bool,
    pub(super) items: BTreeMap<String, CloudItem>,
    pub(super) version: u64,
    pub(super) bytes: u64,
    computers: Vec<Listing>,
    joined: u32,
    /// The tables come from a Hive that kept no list of computers.
    old: bool,
    /// A newer Hive changed the structure so that this one may not read it.
    newer: bool,
    /// The internet ends right after signing in.
    cut_off: bool,
    /// Every text any request tried to send, accepted or not.
    pub(super) pushed: Vec<String>,
}

impl Database {
    fn contents(&self) -> CloudContents {
        let count = self.items.values().filter(|item| {
            !item.deleted && (item.path.contains("/Claims/") || item.path.contains("/Wiki/"))
        });
        CloudContents {
            knowledge: count.count() as u64,
            last_sync_on: self
                .computers
                .iter()
                .map(|computer| computer.last_sync_on.clone())
                .max(),
        }
    }

    fn probe(&self) -> CloudProbe {
        CloudProbe {
            schema_version: if self.newer { 2 } else { 1 },
            min_client_schema: if self.newer { 2 } else { 1 },
            last_version: self.version,
            database_bytes: self.bytes,
        }
    }
}

/// What each service accepts at this moment, shared by every computer of one account.
pub(super) struct Access {
    /// Key by computer identifier.
    neon: BTreeMap<String, String>,
    /// Password by database user.
    mongodb: BTreeMap<String, String>,
    supabase: Vec<String>,
    given: usize,
}

impl Access {
    fn allows(&self, provider: CloudProvider, key: &str) -> bool {
        match provider {
            CloudProvider::Neon => self.neon.values().any(|known| known == key),
            CloudProvider::Mongodb => self
                .mongodb
                .iter()
                .any(|(user, password)| key.contains(&format!("//{user}:{password}@"))),
            CloudProvider::Supabase => self.supabase.iter().any(|known| known == key),
        }
    }
}

#[derive(Clone)]
struct Link {
    database: Rc<RefCell<Database>>,
    refuse: Option<CloudError>,
    provider: CloudProvider,
    access: Rc<RefCell<Access>>,
    key: String,
    computer_id: String,
}

impl Link {
    /// Every call signs in with the key, as a new connection does.
    fn allowed(&self) -> Result<(), CloudError> {
        match self.refuse {
            Some(error) => Err(error),
            None if self.access.borrow().allows(self.provider, &self.key) => Ok(()),
            None => Err(CloudError::Unauthorized),
        }
    }
}

impl CloudStore for Link {
    fn probe(&mut self) -> Result<CloudProbe, CloudError> {
        self.allowed()?;
        let database = self.database.borrow();
        if !database.installed {
            return Err(CloudError::NotInstalled);
        }
        Ok(database.probe())
    }

    fn push(&mut self, items: &[CloudUpload]) -> Result<Vec<PushOutcome>, CloudError> {
        self.allowed()?;
        let mut database = self.database.borrow_mut();
        let sent = items.iter().map(|item| item.content.clone());
        database.pushed.extend(sent);
        Ok(items
            .iter()
            .map(|item| {
                let known = database
                    .items
                    .get(&item.path)
                    .map_or(0, |known| known.version);
                if known != item.base_version {
                    return PushOutcome::Conflict;
                }
                database.version += 1;
                let version = database.version;
                database.items.insert(
                    item.path.clone(),
                    CloudItem {
                        path: item.path.clone(),
                        collection_id: item.collection_id.clone(),
                        content: item.content.clone(),
                        sha256: item.sha256.clone(),
                        version,
                        deleted: item.deleted,
                    },
                );
                PushOutcome::Stored(version)
            })
            .collect())
    }

    fn pull(&mut self, since: u64) -> Result<Vec<CloudItem>, CloudError> {
        self.allowed()?;
        let database = self.database.borrow();
        if database.cut_off {
            return Err(CloudError::Offline);
        }
        let mut items: Vec<_> = database
            .items
            .values()
            .filter(|item| item.version > since)
            .cloned()
            .collect();
        items.sort_by_key(|item| item.version);
        Ok(items)
    }

    fn seen(&mut self, os: &str, day: &str) -> Result<Vec<Listing>, CloudError> {
        self.allowed()?;
        let mut database = self.database.borrow_mut();
        if database.old {
            return Err(CloudError::NotInstalled);
        }
        let known = database
            .computers
            .iter()
            .position(|one| one.computer_id == self.computer_id);
        if let Some(at) = known {
            database.computers[at].last_sync_on = day.to_owned();
        } else {
            database.joined += 1;
            let entry = Listing {
                computer_id: self.computer_id.clone(),
                os: os.to_owned(),
                number: database.joined,
                last_sync_on: day.to_owned(),
            };
            database.computers.push(entry);
        }
        Ok(database.computers.clone())
    }

    fn forget(&mut self, computer_id: &str) -> Result<(), CloudError> {
        self.allowed()?;
        assert_ne!(self.provider, CloudProvider::Neon, "only the owner may");
        let mut database = self.database.borrow_mut();
        database
            .computers
            .retain(|one| one.computer_id != computer_id);
        Ok(())
    }

    fn contents(&mut self) -> Result<CloudContents, CloudError> {
        self.allowed()?;
        let database = self.database.borrow();
        if database.old || self.provider != CloudProvider::Supabase {
            return Err(CloudError::NotInstalled);
        }
        Ok(database.contents())
    }
}

/// A stored key that the credential store cannot read, and one that is no key any more.
const UNREADABLE: &str = "unreadable";
const GARBLED: &str = "garbled";

#[derive(Default)]
struct Keys(RefCell<BTreeMap<String, String>>);

struct KeyView<'a> {
    keys: &'a Keys,
    available: bool,
}

impl CredentialStore for KeyView<'_> {
    fn save(&self, name: &CredentialName, secret: &Secret) -> Result<(), CredentialError> {
        if !self.available {
            return Err(CredentialError::Unavailable);
        }
        let name = format!("{name:?}");
        self.keys
            .0
            .borrow_mut()
            .insert(name, secret.expose().to_owned());
        Ok(())
    }
    fn load(&self, name: &CredentialName) -> Result<Option<Secret>, CredentialError> {
        let keys = self.keys.0.borrow();
        match keys.get(&format!("{name:?}")).cloned() {
            Some(key) if key == UNREADABLE => Err(CredentialError::Invalid),
            key => Ok(key.map(Secret::new)),
        }
    }
    fn remove(&self, name: &CredentialName) -> Result<(), CredentialError> {
        self.keys.0.borrow_mut().remove(&format!("{name:?}"));
        Ok(())
    }
}

/// Three services with one account each.
#[allow(clippy::struct_excessive_bools)] // Each one is a separate thing that can go wrong.
pub(super) struct Fake {
    missing_cli: bool,
    pub(super) signed_in: bool,
    /// Identifier, name and plan.
    pub(super) organizations: Vec<(&'static str, &'static str, &'static str)>,
    /// Service, identifier, name and state.
    pub(super) projects: Vec<(CloudProvider, String, String, &'static str)>,
    cluster: Option<&'static str>,
    pub(super) databases: BTreeMap<&'static str, Rc<RefCell<Database>>>,
    /// Databases of further projects, by project.
    more: BTreeMap<String, Rc<RefCell<Database>>>,
    pub(super) access: Rc<RefCell<Access>>,
    /// Atlas says yes to a removal and keeps the user.
    keep_users: bool,
    /// Creating works, but its answer gets lost.
    lose_answer: bool,
    refuse_creation: Option<CliFailure>,
    /// The database passwords that were command arguments, in order.
    passwords: Vec<String>,
    /// How often Hive tried to change the database password with SQL.
    refused_changes: usize,
    /// Why no official program answers, for example because npm could not start it.
    broken_cli: Option<CliFailure>,
    /// Identifier of the next project, whose address answers again.
    renewed: Option<&'static str>,
    pub(super) refuse_link: Rc<Cell<Option<CloudError>>>,
    addresses: Vec<String>,
    keys: Keys,
    no_store: bool,
    program: Result<bool, CloudError>,
    ran: Vec<String>,
    /// How often Hive reached for a database.
    pub(super) opened: usize,
    /// Something another session does while the database is open.
    pub(super) meanwhile: Option<Box<dyn FnMut()>>,
    inputs: Vec<String>,
    pub(super) has_bot_token: bool,
}

impl Fake {
    fn new() -> Self {
        Self {
            missing_cli: false,
            signed_in: true,
            organizations: vec![("org-one", "Home", "free")],
            projects: Vec::new(),
            cluster: None,
            databases: CloudProvider::ALL
                .iter()
                .map(|provider| (provider.as_str(), Rc::default()))
                .collect(),
            more: BTreeMap::new(),
            access: Rc::new(RefCell::new(Access {
                neon: BTreeMap::new(),
                mongodb: BTreeMap::new(),
                supabase: vec!["sb_secret_hidden".into()],
                given: 0,
            })),
            keep_users: false,
            lose_answer: false,
            refuse_creation: None,
            passwords: Vec::new(),
            refused_changes: 0,
            broken_cli: None,
            renewed: None,
            refuse_link: Rc::default(),
            addresses: Vec::new(),
            keys: Keys::default(),
            no_store: false,
            program: Ok(false),
            ran: Vec::new(),
            opened: 0,
            meanwhile: None,
            inputs: Vec::new(),
            has_bot_token: false,
        }
    }

    pub(super) fn database(&self, provider: CloudProvider) -> Rc<RefCell<Database>> {
        Rc::clone(&self.databases[provider.as_str()])
    }

    fn of_project(&self, provider: CloudProvider, project: &str) -> Rc<RefCell<Database>> {
        self.more
            .get(project)
            .map_or_else(|| self.database(provider), Rc::clone)
    }

    /// The Neon project an owner's connection string belongs to.
    fn owned(&self, owner: &Secret) -> Rc<RefCell<Database>> {
        assert!(owner.expose().starts_with("postgresql://neondb_owner:"));
        let (_, host) = owner.expose().split_once("@ep-").unwrap();
        let project = host.split('.').next().unwrap();
        self.of_project(CloudProvider::Neon, project)
    }

    /// Commands that create or change something in the cloud.
    fn changes(&self) -> Vec<&String> {
        self.ran
            .iter()
            .filter(|line| {
                [
                    "create",
                    "db query",
                    "--yes",
                    "updateDatabaseUser",
                    "neon-install",
                    "neon-add",
                    "neon-remove",
                    "dbusers delete",
                ]
                .iter()
                .any(|word| line.contains(word))
            })
            .collect()
    }

    fn cluster_json(&self) -> Value {
        json!({
            "name": "hive-knowledge",
            "id": "cluster",
            "stateName": "IDLE",
            "connectionStrings": { "standardSrv": "mongodb+srv://hive-knowledge.ab1.mongodb.net" },
            "replicationSpecs": [{ "regionConfigs": [{ "electableSpecs": { "instanceSize": self.cluster } }] }],
        })
    }
}

impl World for Fake {
    fn cli(&self, _provider: CloudProvider) -> CliSource {
        if self.missing_cli {
            CliSource::Missing
        } else {
            CliSource::Npx
        }
    }

    #[allow(clippy::too_many_lines)] // One arm per command of the three services.
    fn run(
        &mut self,
        provider: CloudProvider,
        command: &CloudCommand,
        input: Option<&Secret>,
    ) -> Result<Secret, CliFailure> {
        let line = command.arguments().join(" ");
        self.ran.push(line.clone());
        if let Some((option, password)) = command.database_password() {
            // The only secret that may be an argument, and only for this one command.
            assert_eq!(option, "--db-password");
            assert!(provider == CloudProvider::Supabase && line.starts_with("projects create"));
            assert!(!format!("{command:?}").contains(password.expose()));
            self.passwords.push(password.expose().to_owned());
        }
        self.inputs
            .extend(input.map(|input| input.expose().to_owned()));
        if let Some(failure) = &self.broken_cli {
            return Err(failure.clone());
        }
        if !self.signed_in {
            return Err(CliFailure::Other(None));
        }
        let projects = |fake: &Self| {
            fake.projects
                .iter()
                .filter(|(owner, ..)| *owner == provider)
                .map(|(_, id, name, status)| json!({ "id": id, "name": name, "status": status }))
                .collect::<Vec<_>>()
        };
        let mut words = line.split(' ');
        let answer = match (words.next().unwrap(), words.next().unwrap_or("")) {
            ("orgs" | "organizations", _) => Value::Array(
                self.organizations
                    .iter()
                    .map(|(id, name, plan)| json!({ "id": id, "name": name, "plan": plan }))
                    .collect(),
            ),
            ("projects", "list") => json!({ "projects": projects(self) }),
            ("projects", "create") => {
                if let Some(failure) = &self.refuse_creation {
                    return Err(failure.clone());
                }
                if provider == CloudProvider::Supabase {
                    // What the official program 3.8.0 does without a person at a terminal.
                    if command.database_password().is_none() {
                        return Err(CliFailure::WrongCall);
                    }
                }
                let id = match provider {
                    CloudProvider::Supabase => "abcdefghijklmnopqrst",
                    _ => "project-1",
                };
                let id = self.renewed.take().map_or(id, |renewed| {
                    self.refuse_link.set(None);
                    renewed
                });
                let entry = (
                    provider,
                    id.into(),
                    "hive-knowledge".into(),
                    "ACTIVE_HEALTHY",
                );
                self.projects.push(entry);
                if self.lose_answer {
                    self.signed_in = false;
                    return Err(CliFailure::Other(None));
                }
                json!({ "connection_uris": "postgresql://owner:owner-secret@x" })
            }
            ("projects", "api-keys") => {
                let access = self.access.borrow();
                let mut keys = vec![json!({ "api_key": "sb_publishable_x" })];
                keys.extend(access.supabase.iter().map(|key| json!({ "api_key": key })));
                Value::Array(keys)
            }
            ("connection-string", _) => {
                let project = words.next().unwrap();
                return Ok(Secret::new(format!(
                    "postgresql://neondb_owner:owner-secret@ep-{project}.neon.tech/neondb\n"
                )));
            }
            ("db", "query") => {
                let (_, file) = line.split_once("--file ").unwrap();
                let sql = fs::read_to_string(file.strip_suffix(" --yes").unwrap()).unwrap();
                if sql.contains("alter role postgres") {
                    // 42501: Only superusers can alter privileged roles.
                    self.refused_changes += 1;
                    return Err(CliFailure::Other(None));
                }
                let database = self.database(provider);
                database.borrow_mut().installed = true;
                database.borrow_mut().old = false;
                json!({})
            }
            ("clusters", "list") => match self.cluster {
                Some(_) => json!({ "results": [self.cluster_json()], "totalCount": 1 }),
                None => json!({ "totalCount": 0 }),
            },
            ("clusters", "create") => {
                self.cluster = Some("M0");
                json!({})
            }
            ("clusters", "describe") => self.cluster_json(),
            ("accessLists", "list") => json!({
                "results": self.addresses.iter().map(|address| json!({ "ipAddress": address })).collect::<Vec<_>>(),
                "totalCount": self.addresses.len(),
            }),
            ("accessLists", "create") => {
                self.addresses.push(words.next().unwrap().to_owned());
                self.refuse_link.set(None);
                json!({})
            }
            ("api", "databaseUsers") => {
                let request: Value = serde_json::from_str(input.unwrap().expose()).unwrap();
                let user = request["username"].as_str().unwrap().to_owned();
                let password = request["password"].as_str().unwrap().to_owned();
                let mut access = self.access.borrow_mut();
                let creating = words.next() == Some("createDatabaseUser");
                if creating == access.mongodb.contains_key(&user) {
                    return Err(CliFailure::Other(None));
                }
                access.mongodb.insert(user, password);
                json!({})
            }
            ("dbusers", "list") => {
                let access = self.access.borrow();
                let users = access.mongodb.keys();
                let users: Vec<_> = users.map(|user| json!({ "username": user })).collect();
                json!({ "totalCount": users.len(), "results": users })
            }
            ("dbusers", "delete") => {
                if !self.keep_users {
                    let user = words.next().unwrap();
                    self.access.borrow_mut().mongodb.remove(user);
                }
                json!({})
            }
            other => panic!("unexpected command {other:?}"),
        };
        Ok(Secret::new(answer.to_string()))
    }

    fn keys(&self, key_file: bool) -> Box<dyn CredentialStore + '_> {
        Box::new(KeyView {
            keys: &self.keys,
            available: key_file || !self.no_store,
        })
    }

    fn offers_key_file(&self) -> bool {
        true
    }

    fn open(
        &mut self,
        provider: CloudProvider,
        target: &str,
        key: Secret,
        computer_id: &str,
    ) -> Result<Box<dyn CloudStore>, CloudError> {
        if key.expose() == GARBLED {
            return Err(match provider {
                CloudProvider::Neon => CloudError::InvalidTarget,
                _ => CloudError::Unauthorized,
            });
        }
        assert!(SECRETS.iter().any(|secret| key.expose().contains(secret)));
        assert_eq!(computer_id.len(), 16);
        self.opened += 1;
        if let Some(work) = &mut self.meanwhile {
            work();
        }
        Ok(Box::new(Link {
            database: self.of_project(provider, target),
            refuse: self.refuse_link.get(),
            provider,
            access: Rc::clone(&self.access),
            key: key.expose().to_owned(),
            computer_id: computer_id.to_owned(),
        }))
    }

    fn neon_survey(&mut self, owner: &Secret) -> Result<Option<NeonSurvey>, CloudError> {
        let database = self.owned(owner);
        let database = database.borrow();
        Ok(database.installed.then(|| NeonSurvey {
            probe: database.probe(),
            contents: (!database.old).then(|| database.contents()),
        }))
    }

    fn neon_install(&mut self, owner: &Secret) -> Result<(), CloudError> {
        self.ran.push("neon-install".into());
        let database = self.owned(owner);
        database.borrow_mut().installed = true;
        database.borrow_mut().old = false;
        Ok(())
    }

    fn neon_add(&mut self, _owner: &Secret, computer: &str) -> Result<Secret, CloudError> {
        self.ran.push("neon-add".into());
        let mut access = self.access.borrow_mut();
        access.given += 1;
        let key = format!("computer-secret-{}", access.given);
        access.neon.insert(computer.to_owned(), key.clone());
        Ok(Secret::new(key))
    }

    fn neon_remove(&mut self, owner: &Secret, computer: &str) -> Result<(), CloudError> {
        self.ran.push("neon-remove".into());
        self.access.borrow_mut().neon.remove(computer);
        let database = self.owned(owner);
        let mut database = database.borrow_mut();
        database.computers.retain(|one| one.computer_id != computer);
        Ok(())
    }

    fn mongodb_install(&mut self, _key: &Secret, _computer: &str) -> Result<(), CloudError> {
        self.database(CloudProvider::Mongodb).borrow_mut().installed = true;
        Ok(())
    }

    fn mongodb_program(&mut self) -> Result<(), CloudError> {
        self.program = self.program.map(|_| true);
        self.program.map(|_| ())
    }

    fn remove_mongodb_program(&mut self) -> Result<(), CloudError> {
        self.program = self.program.map(|_| false);
        Ok(())
    }

    fn public_address(&mut self) -> Result<Ipv4Addr, CloudError> {
        Ok(Ipv4Addr::new(8, 8, 4, 4))
    }

    /// The settings really change; the programs of the apps are left out.
    fn apply_settings(
        &mut self,
        user_root: &Path,
        before: &Value,
        after: &Value,
    ) -> Result<AppliedSettings, String> {
        shared_settings::apply_settings_without_apps(user_root, before, after)
    }

    fn has_variable(&self, _name: &str) -> bool {
        self.has_bot_token
    }

    fn wait(&mut self, _time: Duration) {}
}

pub(super) struct Computer {
    pub(super) root: tempfile::TempDir,
    pub(super) world: Fake,
    /// The language of its screens.
    language: InterfaceLanguage,
}

impl Computer {
    pub(super) fn new() -> Self {
        let computer = Self::empty();
        computer.remember("editor", "The user prefers a dark editor");
        computer
    }

    /// A computer with a finished first setup and no knowledge.
    fn empty() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(".hive/config")).unwrap();
        fs::write(root.path().join(".hive/config/user-setup.yml"), SETUP).unwrap();
        Self {
            root,
            world: Fake::new(),
            language: InterfaceLanguage::En,
        }
    }

    /// Sign this computer in to the account of `other`. Nothing else is shared.
    fn sign_in_like(mut self, other: &Self) -> Self {
        self.world.databases.clone_from(&other.world.databases);
        self.world.more.clone_from(&other.world.more);
        self.world.access = Rc::clone(&other.world.access);
        self.world.projects.clone_from(&other.world.projects);
        self.world.cluster = other.world.cluster;
        self
    }

    fn records(&self) -> Records {
        Records::new(self.root.path())
    }

    fn id(&self) -> String {
        self.records().connection().unwrap().computer_id
    }

    /// Follow every question with its first choice until the connection stands.
    fn join(&mut self, provider: &str) -> KnowledgeResult {
        let mut result = self.run(&format!("join {provider}"));
        while result.code == "hive.cloud-confirmation-needed" {
            result = self.choose(&result, 0);
        }
        result
    }

    pub(super) fn remember(&self, key: &str, fact: &str) {
        let root = self.root.path().to_str().unwrap();
        let arguments = [
            "--user-root",
            root,
            "--scope",
            "global",
            "--user-statement",
            fact,
            "--claim-key",
            key,
            "--kind",
            "preference",
            "--subject",
            "tools/editor",
            "--output",
            "json",
        ]
        .map(str::to_owned);
        let result = crate::knowledge::remember::run_remember(&arguments).unwrap();
        assert_eq!(result.exit_code, 0, "{}", result.message);
    }

    pub(super) fn claims(&self) -> Vec<String> {
        let folder = self.root.path().join(".hive/knowledge/Claims/user-root");
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn cloud(&self) -> Option<CloudWikiPreferences> {
        operational_wiki_preferences(self.root.path())
            .unwrap()
            .cloud
    }

    pub(super) fn on(&mut self, day: &str, line: &str) -> KnowledgeResult {
        let mut words = line.split(' ');
        let first = words.next().unwrap();
        let mut arguments: Vec<_> = words.map(str::to_owned).collect();
        let command = if first == "join" {
            arguments.insert(0, "--join".to_owned());
            let (answer, rest) = split_join(&arguments).unwrap();
            arguments = rest;
            Command::Join(answer)
        } else if first == "background" {
            Command::Worker
        } else {
            Command::parse(first).unwrap()
        };
        let result = run_in(
            command,
            &arguments,
            self.root.path(),
            self.language,
            day.to_owned(),
            &mut self.world,
        );
        self.assert_no_secret(&serde_json::to_string(&result).unwrap());
        result
    }

    pub(super) fn run(&mut self, line: &str) -> KnowledgeResult {
        self.on(TODAY, line)
    }

    /// Run the command of one offered choice.
    pub(super) fn choose(&mut self, result: &KnowledgeResult, index: usize) -> KnowledgeResult {
        let command = choices(result)[index]
            .clone()
            .expect("a choice with a command");
        let line = command
            .strip_prefix("hive knowledge cloud ")
            .or_else(|| command.strip_prefix("hive setup --"))
            .unwrap();
        self.run(line)
    }

    pub(super) fn connect(&mut self, provider: &str) -> KnowledgeResult {
        let screen = self.run(&format!("connect --provider {provider}"));
        assert_eq!(
            screen.code, "hive.cloud-confirmation-needed",
            "{}",
            screen.message
        );
        let done = self.choose(&screen, 0);
        assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
        done
    }

    /// No output, record, setting or command argument may hold a secret.
    fn assert_no_secret(&self, text: &str) {
        let mut texts = vec![text.to_owned()];
        texts.extend(self.world.ran.iter().cloned());
        for folder in [".hive/runtime/cloud", ".hive/config"] {
            for entry in fs::read_dir(self.root.path().join(folder))
                .into_iter()
                .flatten()
            {
                texts.push(fs::read_to_string(entry.unwrap().path()).unwrap_or_default());
            }
        }
        for text in texts {
            for secret in SECRETS {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
        }
    }
}

pub(super) fn choices(result: &KnowledgeResult) -> Vec<Option<String>> {
    result.data.as_ref().unwrap()["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|choice| choice["command"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn sb14_nothing_is_created_or_sent_before_the_confirmation() {
    for provider in CloudProvider::ALL {
        let mut computer = Computer::new();
        let line = format!("connect --provider {}", provider.as_str());
        let screen = computer.run(&line);
        assert_eq!(screen.code, "hive.cloud-confirmation-needed");
        assert_eq!((screen.status, screen.exit_code), ("needs-input", 2));
        assert!(screen.message.contains("1 global"), "{}", screen.message);
        // Neither an invented code nor every other answer replaces the shown screen.
        for extra in ["", " --confirm yes", " --plan free --address always"] {
            let again = computer.run(&format!("{line}{extra}"));
            assert_eq!(again.code, "hive.cloud-confirmation-needed", "{extra}");
        }
        assert_eq!(computer.world.changes(), Vec::<&String>::new());
        assert!(computer.world.keys.0.borrow().is_empty());
        assert_eq!(computer.world.program, Ok(false));
        assert!(computer.cloud().is_none());
        let done = computer.choose(&screen, 0);
        assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
        assert_ne!(computer.world.changes(), Vec::<&String>::new());
        assert_eq!(computer.cloud().unwrap().provider, provider);
        assert_eq!(
            computer
                .world
                .database(provider)
                .borrow()
                .contents()
                .knowledge,
            1
        );
    }
}

#[test]
fn sb11_connecting_goes_on_after_a_stop_at_every_step() {
    let mut computer = Computer::new();
    computer.world.missing_cli = true;
    let step = computer.run("connect --provider neon");
    assert_eq!(step.code, "hive.cloud-cli-missing");
    computer.world.missing_cli = false;

    computer.world.signed_in = false;
    let step = computer.run("connect --provider neon");
    assert_eq!(step.code, "hive.cloud-sign-in-needed");
    assert!(step
        .next_action
        .unwrap()
        .contains("npx neon@9.23.0 login --keyring"));
    computer.world.signed_in = true;

    let screen = computer.run("connect --provider neon");
    computer.world.no_store = true;
    let step = computer.choose(&screen, 0);
    assert_eq!(step.code, "hive.cloud-key-file-question");
    assert_eq!(computer.world.changes(), Vec::<&String>::new());
    computer.world.no_store = false;

    // The project is created, but its answer gets lost together with the connection.
    computer.world.lose_answer = true;
    let step = computer.run("connect --provider neon");
    assert_eq!(step.code, "hive.cloud-sign-in-needed");
    assert!(computer.cloud().is_none());
    let status = computer.run("status");
    assert!(status.message.contains("unfinished"), "{}", status.message);
    computer.world.signed_in = true;
    computer.world.lose_answer = false;

    // No second question and no second project.
    let done = computer.run("connect --provider neon");
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    let created = |line: &&String| line.starts_with("projects create");
    assert_eq!(computer.world.ran.iter().filter(created).count(), 1);
    assert!(Records::new(computer.root.path()).connecting().is_none());

    // Running it again only syncs.
    let before = computer.world.changes().len();
    let again = computer.run("connect --provider neon");
    assert_eq!(again.code, "hive.cloud-connected");
    assert_eq!(computer.world.changes().len(), before);
}

#[test]
fn sb11_a_refused_creation_costs_nothing_and_can_run_again() {
    let mut computer = Computer::new();
    computer.world.refuse_creation = Some(CliFailure::Other(None));
    let screen = computer.run("connect --provider supabase");
    let step = computer.choose(&screen, 0);
    assert_eq!(step.code, "hive.cloud-create-failed");
    assert!(computer.cloud().is_none());
    computer.world.refuse_creation = None;
    let done = computer.run("connect --provider supabase");
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
}

#[test]
fn sb12_organizations_free_limits_and_paid_plans() {
    // Several organizations: the user picks, and the plan of each is shown.
    let mut computer = Computer::new();
    computer.world.organizations = vec![("org-a", "Work", "launch"), ("org-b", "집", "free")];
    let step = computer.run("connect --provider neon");
    assert_eq!(step.code, "hive.cloud-organization-question");
    let labels = step.data.as_ref().unwrap()["choices"].to_string();
    assert!(
        labels.contains("Work · paid") && labels.contains("집 · free"),
        "{labels}"
    );
    let paid = computer.choose(&step, 0);
    assert_eq!(paid.code, "hive.cloud-not-free");
    assert!(paid.message.contains("$0.35"), "{}", paid.message);
    let screen = computer.choose(&step, 1);
    assert_eq!(screen.code, "hive.cloud-confirmation-needed");
    let done = computer.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert!(computer
        .world
        .ran
        .iter()
        .all(|line| !line.contains("create") || line.contains("org-b")));

    // No organization at all.
    let mut computer = Computer::new();
    computer.world.organizations.clear();
    let step = computer.run("connect --provider mongodb");
    assert_eq!(step.code, "hive.cloud-organization-missing");

    // Both free Supabase projects are in use.
    let mut computer = Computer::new();
    for name in ["one", "two"] {
        let entry = (
            CloudProvider::Supabase,
            name.into(),
            name.into(),
            "ACTIVE_HEALTHY",
        );
        computer.world.projects.push(entry);
    }
    let step = computer.run("connect --provider supabase");
    assert_eq!(step.code, "hive.cloud-free-projects-used");
    assert_eq!(
        choices(&step)[0].as_deref(),
        Some("hive knowledge cloud connect --provider neon")
    );
    computer.world.projects[0].3 = "INACTIVE";
    let screen = computer.choose(&step, 1);
    assert_eq!(screen.code, "hive.cloud-confirmation-needed");

    // The user reads another plan, or cannot tell: consent changes nothing.
    for index in [1, 2] {
        let step = computer.choose(&screen, index);
        assert_eq!(step.code, "hive.cloud-not-free", "{index}");
    }
    assert_eq!(computer.world.changes(), Vec::<&String>::new());

    // A paid cluster in the Atlas project.
    let mut computer = Computer::new();
    let entry = (
        CloudProvider::Mongodb,
        "p1".into(),
        "hive-knowledge".into(),
        "",
    );
    computer.world.projects.push(entry);
    computer.world.cluster = Some("M10");
    let step = computer.run("connect --provider mongodb --address always");
    assert_eq!(step.code, "hive.cloud-not-free");
    assert_eq!(computer.world.changes(), Vec::<&String>::new());
}

#[test]
fn sb12_a_foreign_project_with_the_same_name_is_not_used_without_asking() {
    for provider in CloudProvider::ALL {
        let mut computer = Computer::new();
        let id = "abcdefghijklmnopqrst";
        let entry = (
            provider,
            id.into(),
            "hive-knowledge".into(),
            "ACTIVE_HEALTHY",
        );
        computer.world.projects.push(entry);
        computer.world.cluster = Some("M0");
        let screen = computer.run(&format!("connect --provider {}", provider.as_str()));
        assert!(
            screen.message.contains("existing project"),
            "{}",
            screen.message
        );
        let step = computer.choose(&screen, 0);
        assert_eq!(step.code, "hive.cloud-project-question", "{}", step.message);
        assert!(!computer.world.database(provider).borrow().installed);
        let done = computer.choose(&step, 0);
        assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
        assert!(!computer
            .world
            .ran
            .iter()
            .any(|line| line.contains("projects create")));
    }
}

#[test]
fn sb13_settings_without_a_cloud_stay_as_they_are() {
    let mut computer = Computer::new();
    let file = computer.root.path().join(".hive/config/user-setup.yml");
    assert!(computer.cloud().is_none());
    for line in ["status", "sync", "disconnect"] {
        assert_eq!(computer.run(line).exit_code, 0, "{line}");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), SETUP);
    assert_eq!(computer.world.ran, Vec::<String>::new());
    computer.connect("neon");
    assert!(fs::read_to_string(&file)
        .unwrap()
        .contains("provider: neon"));
    computer.run("disconnect");
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("cloud") && !text.contains("neon"), "{text}");
}

#[test]
fn sb21_another_service_keeps_the_knowledge_and_starts_a_new_first_sync() {
    let mut computer = Computer::new();
    computer.connect("mongodb");
    let claims = computer.claims();
    let screen = computer.run("connect --provider neon");
    assert!(
        screen.message.contains("replaces MongoDB Atlas"),
        "{}",
        screen.message
    );
    // Until the end the old connection keeps working.
    assert_eq!(computer.run("sync").code, "hive.cloud-synced");
    let done = computer.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert_eq!(done.data.as_ref().unwrap()["sent"], 1);
    assert_eq!(computer.claims(), claims);
    assert_eq!(computer.cloud().unwrap().provider, CloudProvider::Neon);
    let database = |provider| {
        computer
            .world
            .database(provider)
            .borrow()
            .contents()
            .knowledge
    };
    assert_eq!(database(CloudProvider::Neon), 1);
    assert_eq!(database(CloudProvider::Mongodb), 1, "the old copy stays");
    assert_eq!(computer.world.keys.0.borrow().len(), 1);
    assert_eq!(computer.world.program, Ok(false));
}

#[test]
fn disconnecting_removes_only_what_this_computer_keeps_about_the_cloud() {
    let mut computer = Computer::new();
    computer.connect("mongodb");
    let claims = computer.claims();
    let done = computer.run("disconnect");
    assert_eq!(done.code, "hive.cloud-disconnected");
    assert!(done
        .message
        .contains("delete the project `hive-knowledge` yourself"));
    assert!(computer.cloud().is_none());
    assert!(computer.world.keys.0.borrow().is_empty());
    assert_eq!(computer.world.program, Ok(false));
    let records = Records::new(computer.root.path());
    assert!(records.connection().is_none());
    assert_eq!(computer.claims(), claims);
    let items = computer.world.database(CloudProvider::Mongodb);
    assert_eq!(items.borrow().contents().knowledge, 1);
    assert_eq!(computer.world.projects.len(), 1);
}

#[test]
fn the_mongodb_password_travels_only_on_standard_input() {
    let mut computer = Computer::new();
    computer.connect("mongodb");
    let request: Value = serde_json::from_str(&computer.world.inputs[0]).unwrap();
    assert!(request["password"].as_str().unwrap().starts_with("Hv7-"));
    assert_eq!(
        request["roles"],
        json!([{ "databaseName": "hive_knowledge", "roleName": "readWrite" }])
    );
    // `assert_no_secret` looked through every argument, record and result already.
    assert!(computer
        .world
        .ran
        .iter()
        .any(|line| line.contains("createDatabaseUser")));
    assert!(computer
        .world
        .ran
        .iter()
        .any(|line| line.contains("--tier M0")));
}

#[test]
fn a_changed_address_is_added_only_with_consent() {
    for (index, asks) in [(0, false), (1, true)] {
        let mut computer = Computer::new();
        let screen = computer.run("connect --provider mongodb");
        computer.choose(&screen, index);
        assert_eq!(computer.world.addresses, ["8.8.4.4"]);
        computer.world.addresses.clear();
        computer
            .world
            .refuse_link
            .set(Some(CloudError::AddressNotAllowed));
        let result = computer.run("sync");
        if asks {
            assert_eq!(result.code, "hive.cloud-address-question");
            assert_eq!(computer.world.addresses, Vec::<String>::new());
            let result = computer.choose(&result, 1);
            assert_eq!(result.code, "hive.cloud-synced", "{}", result.message);
            assert!(computer
                .world
                .ran
                .iter()
                .any(|line| line.contains("--deleteAfter")));
        } else {
            assert_eq!(result.code, "hive.cloud-synced", "{}", result.message);
        }
        assert_eq!(computer.world.addresses, ["8.8.4.4"]);
    }
}

#[test]
fn a_paid_plan_stops_sync_and_an_unread_one_falls_back_to_the_last_check() {
    let mut computer = Computer::new();
    computer.connect("neon");
    let orgs = |computer: &Computer| {
        let read = |line: &&String| line.starts_with("orgs list");
        computer.world.ran.iter().filter(read).count()
    };
    let before = orgs(&computer);
    computer.run("sync");
    assert_eq!(orgs(&computer), before, "once a day is enough");

    computer.world.signed_in = false;
    let result = computer.on("2026-12-26", "sync");
    assert_eq!(result.code, "hive.cloud-synced");
    assert!(
        result.message.contains("Last checked on 2026-12-25"),
        "{}",
        result.message
    );
    let result = computer.on("2027-04-01", "sync");
    assert_eq!(result.code, "hive.cloud-sync-stopped", "after ninety days");

    computer.world.signed_in = true;
    computer.world.organizations[0].2 = "launch";
    computer.remember("shell", "The user prefers a quiet shell");
    let sent = computer
        .world
        .database(CloudProvider::Neon)
        .borrow()
        .items
        .len();
    for _ in 0..2 {
        let result = computer.on("2027-04-02", "sync");
        assert_eq!(result.code, "hive.cloud-sync-stopped");
    }
    let now = computer
        .world
        .database(CloudProvider::Neon)
        .borrow()
        .items
        .len();
    assert_eq!(now, sent);
    computer.world.organizations[0].2 = "free";
    assert_eq!(computer.on("2027-04-02", "sync").code, "hive.cloud-synced");
}

#[test]
fn a_full_database_stops_only_sending() {
    let mut computer = Computer::new();
    computer.connect("neon");
    let database = computer.world.database(CloudProvider::Neon);
    database.borrow_mut().bytes = 960_000_000;
    computer.remember("shell", "The user prefers a quiet shell");
    let result = computer.run("sync");
    assert_eq!(result.code, "hive.cloud-synced");
    assert_eq!(result.data.as_ref().unwrap()["waiting"], 1);
    assert!(
        result.message.contains("Uploads have stopped"),
        "{}",
        result.message
    );
    database.borrow_mut().bytes = 1;
    assert_eq!(computer.run("sync").data.unwrap()["sent"], 1);
}

#[test]
fn a_deletion_from_another_computer_is_backed_up_first() {
    let mut computer = Computer::new();
    computer.connect("neon");
    let database = computer.world.database(CloudProvider::Neon);
    let name = computer.claims()[0].clone();
    {
        let mut database = database.borrow_mut();
        database.version += 1;
        let version = database.version;
        let item = database
            .items
            .values_mut()
            .find(|item| item.path.ends_with(&name))
            .unwrap();
        item.deleted = true;
        item.content = String::new();
        item.sha256 = hive_core::sha256_digest(b"");
        item.version = version;
    }
    let result = computer.run("sync");
    assert_eq!(result.code, "hive.cloud-synced", "{}", result.message);
    assert_eq!(computer.claims(), Vec::<String>::new());
    let backup = result.data.unwrap()["backups"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let copy = computer
        .root
        .path()
        .join(backup)
        .join(".hive/portable/collections/user-root/Claims")
        .join(name);
    assert!(fs::read_to_string(copy).unwrap().contains("dark editor"));
}

#[test]
fn two_commands_never_work_at_once() {
    let mut computer = Computer::new();
    let records = Records::new(computer.root.path());
    let lock = records.lock().unwrap();
    assert!(lock.is_some());
    for line in ["connect --provider neon", "sync", "disconnect"] {
        assert_eq!(computer.run(line).code, "hive.cloud-busy", "{line}");
    }
    assert_eq!(computer.run("status").exit_code, 0);
    drop(lock);
    computer.connect("neon");
}

#[test]
fn a_person_sees_the_screen_and_the_command_of_each_choice() {
    let mut computer = Computer::new();
    let screen = computer.run("connect --provider neon");
    let value = serde_json::to_value(&screen).unwrap();
    let text = human(&value, false).unwrap();
    assert!(
        text.contains("1. Connect (recommended)\n   hive knowledge cloud connect"),
        "{text}"
    );
    assert!(!text.contains("failed"), "{text}");
    let rendered = crate::human_output::render(&value, InterfaceLanguage::Ko, "knowledge");
    assert!(rendered.contains("고른 항목 아래의 명령"), "{rendered}");
    let done = computer.choose(&screen, 0);
    let mut value = serde_json::to_value(&done).unwrap();
    assert!(crate::notice::decorate(&mut value, "knowledge"));
    let text = crate::human_output::render(&value, InterfaceLanguage::En, "knowledge");
    assert!(text.contains("Apollon"), "{text}");
    assert!(text.contains("Files sent to the cloud: 1"), "{text}");
    assert!(text.contains("Connected to Neon."), "{text}");
}

#[test]
fn unknown_values_and_lists_are_refused() {
    let mut computer = Computer::new();
    for line in [
        "connect",
        "connect --provider firebase",
        "connect --provider supabase --plan gratis",
        "connect --provider mongodb --address everyone",
        "sync --provider neon",
        "sync --allow-mass-delete maybe",
    ] {
        assert_eq!(computer.run(line).exit_code, 2, "{line}");
    }
    assert_eq!(computer.world.ran, Vec::<String>::new());
    let read = |text: &str| listed(&Secret::new(text.to_owned()));
    assert_eq!(read("not json"), None);
    assert_eq!(read(r#"{"error":"x"}"#), None);
    assert_eq!(read(r#"{"totalCount":0}"#), Some(Vec::new()));
}

#[test]
fn the_region_follows_the_time_zone() {
    let near = |offset, language| {
        CloudProvider::ALL.map(|provider| region(provider, Some(offset), language))
    };
    assert_eq!(
        near(540, InterfaceLanguage::Ko),
        ["aws-ap-southeast-1", "AP_NORTHEAST_2", "ap-northeast-2"]
    );
    assert_eq!(near(540, InterfaceLanguage::En)[2], "ap-northeast-1");
    assert_eq!(near(60, InterfaceLanguage::En)[0], "aws-eu-central-1");
    assert_eq!(near(-480, InterfaceLanguage::En)[1], "US_WEST_2");
    assert_eq!(near(-300, InterfaceLanguage::En)[2], "us-east-1");
}

#[test]
fn setup_offers_the_services_without_connecting() {
    let computer = Computer::new();
    let mut data = None;
    let line = super::command::setup_offer(computer.root.path(), InterfaceLanguage::Ko, &mut data);
    assert!(line.unwrap().contains("--provider neon"));
    let offer = &data.unwrap()["cloud_sync"];
    assert_eq!(offer["question_pending"], true);
    let ids: Vec<_> = offer["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|choice| choice["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["off", "neon", "mongodb", "supabase"]);
    assert!(!Path::new(&computer.root.path().join(".hive/runtime/cloud")).exists());
}

#[path = "computers_tests.rs"]
mod computers_tests;
#[path = "guide_tests.rs"]
mod guide_tests;
#[path = "keep_here_tests.rs"]
mod keep_here_tests;
#[path = "real_service_tests.rs"]
mod real_service_tests;
#[path = "upgrade_tests.rs"]
mod upgrade_tests;

/// A project of this computer with `count` facts, as `remember` in a project leaves them.
fn project_knowledge(computer: &Computer, count: usize) -> Vec<String> {
    use hive_wiki::collection::{CollectionKind, CollectionState, CollectionVisibility};
    use hive_wiki::store::{CollectionRegistration, RagStore};

    let collection = format!("collection-{}", "a".repeat(64));
    let store = RagStore::open(computer.root.path()).unwrap();
    store.ensure_registry().unwrap();
    store
        .register_collection(CollectionRegistration {
            collection_id: Some(collection.clone()),
            kind: CollectionKind::RegisteredProject,
            state: CollectionState::Detached,
            aliases: vec!["project-alpha".to_owned()],
            local_locator: None,
            source_project_id: Some("project-alpha".to_owned()),
            default_visibility: CollectionVisibility::ProjectPrivate,
            portable_identity: None,
            reviewed_inventory_digest: None,
        })
        .unwrap();
    let global = computer
        .root
        .path()
        .join(".hive/knowledge/Claims/user-root");
    let text = fs::read_to_string(global.join(&computer.claims()[0])).unwrap();
    let locator = format!(".hive/knowledge/Claims/user-root/{}", computer.claims()[0]);
    let claim = hive_wiki::rag::parse_claim_markdown(&locator, &text).unwrap();
    let folder = computer
        .root
        .path()
        .join(".hive/knowledge/Claims")
        .join(&collection);
    fs::create_dir_all(&folder).unwrap();
    (0..count)
        .map(|number| {
            let mut claim = claim.clone();
            claim.claim_id = format!("claim-{}", number.to_string().repeat(64));
            claim.claim_key = format!("project.fact-{number}");
            claim.collection_id.clone_from(&collection);
            claim.visibility = hive_wiki::rag::RagVisibility::ProjectPrivate;
            claim.locator = format!(".hive/knowledge/Claims/{collection}/{}.md", claim.claim_id);
            claim.digest = hive_wiki::rag::claim_digest(&claim);
            fs::write(
                computer.root.path().join(&claim.locator),
                hive_wiki::rag::render_claim_markdown(&claim).unwrap(),
            )
            .unwrap();
            store.rebuild().unwrap();
            format!(
                ".hive/portable/collections/{collection}/Claims/{}.md",
                claim.claim_id
            )
        })
        .collect()
}

#[test]
fn connect_says_projects_stay_here() {
    for (language, lines) in [
        (
            InterfaceLanguage::En,
            [
                "- Knowledge to send: 1 global. This includes 0 marked confidential",
                "- Knowledge that stays here: 2 from projects. Project knowledge is kept only on this computer. Other computers do not see it, and the cloud holds no backup of it",
                "2 pieces of project knowledge stay only on this computer. Only global knowledge is shared through the cloud. Project knowledge sent earlier stays in the cloud but is no longer updated.",
            ],
        ),
        (
            InterfaceLanguage::Ko,
            [
                "- 올릴 지식: 전역 1개. 이 가운데 기밀 표시 0개도 함께 올림",
                "- 올리지 않는 지식: 프로젝트 2개. 프로젝트 지식은 이 컴퓨터에만 보관하며 다른 컴퓨터에 보이지 않음. 클라우드에 백업되지도 않음",
                "프로젝트 지식 2개는 이 컴퓨터에만 보관합니다. 클라우드로 함께 쓰는 것은 전역 지식뿐입니다. 전에 올라간 프로젝트 지식은 클라우드에 그대로 남지만 더는 갱신되지 않습니다.",
            ],
        ),
    ] {
        let mut computer = Computer::new();
        computer.language = language;
        project_knowledge(&computer, 2);
        let screen = computer.run("connect --provider neon");
        for line in &lines[..2] {
            assert!(screen.message.contains(line), "{}", screen.message);
        }
        let done = computer.choose(&screen, 0);
        assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
        let status = computer.run("status");
        assert!(status.message.contains(lines[2]), "{}", status.message);
        // It is information, not a problem of the last sync.
        for label in ["Problem of the last sync", "마지막 동기화의 문제"] {
            assert!(!status.message.contains(label), "{}", status.message);
        }
        let data = status.data.unwrap();
        assert_eq!(data["problems"], serde_json::json!([]));
        assert_eq!(data["information"], serde_json::json!([lines[2]]));
    }
}

#[test]
fn joining_with_only_project_knowledge_asks_nothing_about_combining() {
    let mut first = Computer::new();
    first.connect("neon");
    let mut second = Computer::new().sign_in_like(&first);
    project_knowledge(&second, 2);
    let global = second.root.path().join(".hive/knowledge/Claims/user-root");
    fs::remove_file(global.join(&second.claims()[0])).unwrap();
    hive_wiki::store::RagStore::open(second.root.path())
        .unwrap()
        .rebuild()
        .unwrap();
    let screen = second.run("join neon");
    assert_eq!(screen.code, "hive.cloud-confirmation-needed");
    assert!(
        screen
            .message
            .contains("(counts project data sent earlier; only global knowledge is received)"),
        "{}",
        screen.message
    );
    let done = second.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
}

#[test]
fn status_counts_the_marks_that_wait() {
    use hive_wiki::cloud_sync::{CloudConflict, CloudConflictKind, CloudItem};

    let mut computer = Computer::new();
    computer.connect("neon");
    let quiet = computer.run("status");
    assert!(
        !quiet.message.contains("Marks of moved") && !quiet.message.contains("not sent"),
        "{}",
        quiet.message
    );
    // The global fact moved into a project: its mark stays here.
    let moved = project_knowledge(&computer, 1);
    let name = computer.claims()[0].clone();
    let locator = format!(".hive/knowledge/Claims/user-root/{name}");
    let file = computer.root.path().join(&locator);
    let text = fs::read_to_string(&file).unwrap();
    let mut claim = hive_wiki::rag::parse_claim_markdown(&locator, &text).unwrap();
    let new_id = moved[0].rsplit('/').next().unwrap().trim_end_matches(".md");
    claim.lifetime = Some(hive_wiki::rag::ClaimLifetime {
        deprecated: Some(hive_wiki::rag::ClaimDeprecation {
            at: "2026-12-24T00:00:00Z".to_owned(),
            reason: "moved".to_owned(),
            replaced_by: Some(new_id.to_owned()),
        }),
        ..hive_wiki::rag::ClaimLifetime::default()
    });
    fs::write(
        &file,
        hive_wiki::rag::render_claim_markdown(&claim).unwrap(),
    )
    .unwrap();
    let cloud = computer.cloud().unwrap();
    let records = computer.records();
    let mut state = records.state(&cloud);
    let path = format!(
        ".hive/portable/collections/user-root/Claims/claim-{}.md",
        "f".repeat(64)
    );
    state.conflicts.insert(
        path.clone(),
        CloudConflict {
            kind: CloudConflictKind::SuppressedPage,
            cloud: CloudItem {
                path,
                collection_id: "user-root".to_owned(),
                content: String::new(),
                sha256: hive_core::sha256_digest(b""),
                version: 1,
                deleted: true,
            },
        },
    );
    records.save_state(&cloud, &state).unwrap();

    let status = computer.run("status");
    for line in [
        "- Changed or forgotten here, but that record is not sent: 1. Your other computers may still use it",
        "- Marks of moved knowledge waiting here: 1. They apply only if the new knowledge arrives, which may never happen",
    ] {
        assert!(status.message.contains(line), "{}", status.message);
    }
    let data = status.data.unwrap();
    assert_eq!(data["moved_marks_kept_from_cloud"], 1);
    assert_eq!(data["moved_marks_waiting_here"], 1);
    let synced = computer.run("sync");
    assert!(
        synced.message.contains("that record is not sent: 1."),
        "{}",
        synced.message
    );
    assert_eq!(synced.data.unwrap()["moved_marks_kept_from_cloud"], 1);
}

#[test]
fn old_project_conflict_is_not_asked() {
    use hive_wiki::cloud_sync::{CloudConflict, CloudConflictKind, CloudItem};

    let mut computer = Computer::new();
    computer.connect("neon");
    let paths = project_knowledge(&computer, 2);
    let cloud = computer.cloud().unwrap();
    let records = computer.records();
    let mut state = records.state(&cloud);
    state.conflicts.insert(
        paths[0].clone(),
        CloudConflict {
            kind: CloudConflictKind::DeletedInCloud,
            cloud: CloudItem {
                path: paths[0].clone(),
                collection_id: format!("collection-{}", "a".repeat(64)),
                content: String::new(),
                sha256: hive_core::sha256_digest(b""),
                version: 1,
                deleted: true,
            },
        },
    );
    state.held.insert(paths[1].clone());
    records.save_state(&cloud, &state).unwrap();

    let synced = computer.run("sync");
    assert_eq!(synced.code, "hive.cloud-synced", "{}", synced.message);
    let data = synced.data.unwrap();
    assert_eq!(data["conflicts"], serde_json::json!([]));
    assert_eq!(data["held"], serde_json::json!([]));
    let asked = computer.run("conflicts");
    assert_eq!(asked.code, "hive.cloud-no-conflicts", "{}", asked.message);
    let status = computer.run("status").data.unwrap();
    assert_eq!(status["conflicts"], 0);
    assert_eq!(status["held"], 0);
    let after = records.state(&cloud);
    assert_eq!(after.conflicts, state.conflicts);
    assert_eq!(after.held, state.held);
}
