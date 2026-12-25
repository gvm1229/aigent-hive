//! Everything the cloud commands touch outside the knowledge store (OV170-274): the official
//! programs, the credential store, the databases and the clock. Tests replace it.

use super::cost::{CloudCommand, CloudProvider};
use super::credential::{CredentialStore, Secret, SystemStore};
use super::mongodb::Mongodb;
use super::mongodb_program::{download, MongodbProgram};
use super::neon::{Neon, NeonOwner, NeonSurvey};
use super::official_cli::{self, CliFailure, CliSource};
use super::store::{CloudError, CloudStore};
use super::supabase::Supabase;
use crate::user_setup::shared_settings::{self, AppliedSettings};
use serde_json::Value;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) trait World {
    fn cli(&self, provider: CloudProvider) -> CliSource;
    fn run(
        &mut self,
        provider: CloudProvider,
        command: &CloudCommand,
        input: Option<&Secret>,
    ) -> Result<Secret, CliFailure>;
    /// The place for keys; a file only after the user agreed.
    fn keys(&self, key_file: bool) -> Box<dyn CredentialStore + '_>;
    /// Whether this system may fall back to a key file.
    fn offers_key_file(&self) -> bool;
    /// Connect with the key of this computer.
    fn open(
        &mut self,
        provider: CloudProvider,
        target: &str,
        key: Secret,
        computer_id: &str,
    ) -> Result<Box<dyn CloudStore>, CloudError>;
    /// Look at the Neon database of this owner. `None`: it holds no Hive tables.
    fn neon_survey(&mut self, owner: &Secret) -> Result<Option<NeonSurvey>, CloudError>;
    fn neon_install(&mut self, owner: &Secret) -> Result<(), CloudError>;
    /// Give this computer its own role and return its key.
    fn neon_add(&mut self, owner: &Secret, computer_id: &str) -> Result<Secret, CloudError>;
    /// Take the role of one computer away.
    fn neon_remove(&mut self, owner: &Secret, computer_id: &str) -> Result<(), CloudError>;
    fn mongodb_install(&mut self, key: &Secret, computer_id: &str) -> Result<(), CloudError>;
    /// Download the separate MongoDB program unless the right one is here.
    fn mongodb_program(&mut self) -> Result<(), CloudError>;
    fn remove_mongodb_program(&mut self) -> Result<(), CloudError>;
    fn public_address(&mut self) -> Result<Ipv4Addr, CloudError>;
    /// Replace the user settings, which also updates the apps the user selected.
    fn apply_settings(
        &mut self,
        user_root: &Path,
        before: &Value,
        after: &Value,
    ) -> Result<AppliedSettings, String>;
    /// Whether an environment variable holds something. Its value is never passed on.
    fn has_variable(&self, name: &str) -> bool;
    fn wait(&mut self, time: Duration);
}

pub(super) struct RealWorld {
    pub(super) user_root: PathBuf,
}

impl RealWorld {
    fn program(&self) -> MongodbProgram {
        MongodbProgram::new(&self.user_root)
    }
}

impl World for RealWorld {
    fn cli(&self, provider: CloudProvider) -> CliSource {
        official_cli::source(provider)
    }

    fn run(
        &mut self,
        provider: CloudProvider,
        command: &CloudCommand,
        input: Option<&Secret>,
    ) -> Result<Secret, CliFailure> {
        official_cli::run(provider, command, input)
    }

    fn keys(&self, key_file: bool) -> Box<dyn CredentialStore + '_> {
        key_store(&self.user_root, key_file)
    }

    fn offers_key_file(&self) -> bool {
        cfg!(target_os = "linux")
    }

    fn open(
        &mut self,
        provider: CloudProvider,
        target: &str,
        key: Secret,
        computer_id: &str,
    ) -> Result<Box<dyn CloudStore>, CloudError> {
        let computer = computer_id.to_owned();
        Ok(match provider {
            CloudProvider::Neon => Box::new(Neon::new(&key, computer)?),
            CloudProvider::Mongodb => Box::new(Mongodb::new(self.program(), &key, computer)?),
            CloudProvider::Supabase => Box::new(Supabase::new(target, key, computer)?),
        })
    }

    fn neon_survey(&mut self, owner: &Secret) -> Result<Option<NeonSurvey>, CloudError> {
        NeonOwner::new(owner)?.survey()
    }

    fn neon_install(&mut self, owner: &Secret) -> Result<(), CloudError> {
        NeonOwner::new(owner)?.install()
    }

    fn neon_add(&mut self, owner: &Secret, computer_id: &str) -> Result<Secret, CloudError> {
        NeonOwner::new(owner)?.add_computer(computer_id)
    }

    fn neon_remove(&mut self, owner: &Secret, computer_id: &str) -> Result<(), CloudError> {
        NeonOwner::new(owner)?.remove_computer(computer_id)
    }

    fn mongodb_install(&mut self, key: &Secret, computer_id: &str) -> Result<(), CloudError> {
        Mongodb::new(self.program(), key, computer_id.to_owned())?
            .install()
            .map(|_| ())
    }

    fn mongodb_program(&mut self) -> Result<(), CloudError> {
        self.program().install(download)
    }

    fn remove_mongodb_program(&mut self) -> Result<(), CloudError> {
        self.program().remove()
    }

    fn public_address(&mut self) -> Result<Ipv4Addr, CloudError> {
        super::mongodb_access::public_address(download)
    }

    fn apply_settings(
        &mut self,
        user_root: &Path,
        before: &Value,
        after: &Value,
    ) -> Result<AppliedSettings, String> {
        shared_settings::apply_settings(user_root, before, after)
    }

    fn has_variable(&self, name: &str) -> bool {
        std::env::var_os(name).is_some_and(|value| !value.is_empty())
    }

    fn wait(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

#[cfg(target_os = "linux")]
fn key_store(user_root: &Path, key_file: bool) -> Box<dyn CredentialStore> {
    if key_file {
        Box::new(super::credential::OwnerFileStore::after_consent(user_root))
    } else {
        Box::new(SystemStore)
    }
}

#[cfg(not(target_os = "linux"))]
fn key_store(_user_root: &Path, _key_file: bool) -> Box<dyn CredentialStore> {
    Box::new(SystemStore)
}
