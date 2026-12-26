//! Cloud keys in the operating system's own credential store.
//!
//! Windows Credential Manager, the macOS keychain, or the Linux Secret Service through its
//! official `secret-tool`. A Linux computer without that service can use a file only its owner
//! may read, and only after the user agreed. The key never enters a setting, a backup, a
//! command argument, an error or a log.

use super::store::CloudError;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use std::path::Path;

const SERVICE: &str = "aigent-hive-cloud";
/// Every computer has its own database user, named after this and its random identifier.
pub(super) const ROLE_PREFIX: &str = "hive_sync_";

/// Text that must never be shown. `Debug` hides it and nothing can serialize it.
#[derive(Eq, PartialEq)]
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) const fn new(value: String) -> Self {
        Self(value)
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

/// Wipe the text once nobody needs it. Copies the operating system made are out of reach.
impl Drop for Secret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
        std::hint::black_box(&bytes);
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("<hidden>")
    }
}

/// Name of the database user of one computer. It goes into SQL text and addresses, so only
/// lowercase letters and digits may pass.
pub(super) fn role_name(computer_id: &str) -> Result<String, CloudError> {
    let valid = (8..=40).contains(&computer_id.len())
        && computer_id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    if valid {
        Ok(format!("{ROLE_PREFIX}{computer_id}"))
    } else {
        Err(CloudError::InvalidTarget)
    }
}

/// 192 random bits. The fixed start satisfies Neon's rule for mixed kinds of characters.
pub(super) fn new_password() -> Result<String, CloudError> {
    let mut random = [0_u8; 24];
    getrandom::fill(&mut random).map_err(|_| CloudError::Database)?;
    Ok(format!("Hv7-{}", URL_SAFE_NO_PAD.encode(random)))
}

/// Why the store could not answer. It never carries the key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CredentialError {
    /// This computer has no usable credential store. macOS always has a keychain, so only the
    /// Windows and Linux stores build this; without the attribute the macOS lint run fails.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Unavailable,
    /// The store refused, or stayed locked.
    Refused,
    /// The stored value or its file is not in the expected form.
    Invalid,
}

impl CredentialError {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "hive.cloud-credential-unavailable",
            Self::Refused => "hive.cloud-credential-refused",
            Self::Invalid => "hive.cloud-credential-invalid",
        }
    }
}

/// Which key is meant: one per user root, provider and project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CredentialName(String);

impl CredentialName {
    /// The user root enters only as a short digest, so two Hive homes on one computer never
    /// share a key and no folder name reaches the store.
    pub(crate) fn new(user_root: &Path, provider: &str, target: &str) -> Self {
        let root = std::fs::canonicalize(user_root).unwrap_or_else(|_| user_root.to_path_buf());
        let digest = hive_core::sha256_digest(root.to_string_lossy().as_bytes());
        let digest = digest.trim_start_matches("sha256:");
        Self(format!("{provider}:{target}:{}", &digest[..16]))
    }
}

/// A place that keeps keys.
pub(crate) trait CredentialStore {
    /// Save or replace.
    fn save(&self, name: &CredentialName, secret: &Secret) -> Result<(), CredentialError>;
    fn load(&self, name: &CredentialName) -> Result<Option<Secret>, CredentialError>;
    /// Removing a missing key succeeds.
    fn remove(&self, name: &CredentialName) -> Result<(), CredentialError>;
}

/// The credential store of this operating system.
pub(crate) struct SystemStore;

#[cfg(windows)]
impl SystemStore {
    fn entry(name: &CredentialName) -> Result<keyring_core::Entry, CredentialError> {
        use keyring_core::api::CredentialStoreApi;
        let store =
            windows_native_keyring_store::Store::new().map_err(|_| CredentialError::Unavailable)?;
        // `Local` keeps the key on this computer; the default would follow a company account.
        let target = format!("{SERVICE}:{}", name.0);
        let options = [("target", target.as_str()), ("persistence", "Local")].into();
        store
            .build(SERVICE, &name.0, Some(&options))
            .map_err(|_| CredentialError::Invalid)
    }

    fn problem(error: &keyring_core::Error) -> CredentialError {
        match error {
            keyring_core::Error::NoStorageAccess(_) => CredentialError::Unavailable,
            keyring_core::Error::BadEncoding(_)
            | keyring_core::Error::BadDataFormat(..)
            | keyring_core::Error::TooLong(..)
            | keyring_core::Error::Invalid(..) => CredentialError::Invalid,
            _ => CredentialError::Refused,
        }
    }
}

#[cfg(windows)]
impl CredentialStore for SystemStore {
    fn save(&self, name: &CredentialName, secret: &Secret) -> Result<(), CredentialError> {
        Self::entry(name)?
            .set_password(secret.expose())
            .map_err(|error| Self::problem(&error))
    }

    fn load(&self, name: &CredentialName) -> Result<Option<Secret>, CredentialError> {
        match Self::entry(name)?.get_password() {
            Ok(value) => Ok(Some(Secret::new(value))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(error) => Err(Self::problem(&error)),
        }
    }

    fn remove(&self, name: &CredentialName) -> Result<(), CredentialError> {
        match Self::entry(name)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(error) => Err(Self::problem(&error)),
        }
    }
}

#[cfg(target_os = "macos")]
const ITEM_NOT_FOUND: i32 = -25300;

#[cfg(target_os = "macos")]
impl CredentialStore for SystemStore {
    fn save(&self, name: &CredentialName, secret: &Secret) -> Result<(), CredentialError> {
        security_framework::passwords::set_generic_password(
            SERVICE,
            &name.0,
            secret.expose().as_bytes(),
        )
        .map_err(|_| CredentialError::Refused)
    }

    fn load(&self, name: &CredentialName) -> Result<Option<Secret>, CredentialError> {
        match security_framework::passwords::get_generic_password(SERVICE, &name.0) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(|value| Some(Secret::new(value)))
                .map_err(|_| CredentialError::Invalid),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(_) => Err(CredentialError::Refused),
        }
    }

    fn remove(&self, name: &CredentialName) -> Result<(), CredentialError> {
        match security_framework::passwords::delete_generic_password(SERVICE, &name.0) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
            Err(_) => Err(CredentialError::Refused),
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::OwnerFileStore;

#[cfg(target_os = "linux")]
mod linux {
    use super::{CredentialError, CredentialName, CredentialStore, Secret, SystemStore, SERVICE};
    use std::fs;
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// System folders only, so a changed `PATH` cannot swap the program that sees the key.
    const TOOLS: [&str; 3] = [
        "/usr/bin/secret-tool",
        "/usr/local/bin/secret-tool",
        "/run/current-system/sw/bin/secret-tool",
    ];
    /// A locked store may ask the user to unlock it on screen.
    const WAIT: Duration = Duration::from_secs(60);
    const MAX_FILE_BYTES: u64 = 4096;

    pub(super) struct ToolAnswer {
        pub(super) success: bool,
        pub(super) output: Vec<u8>,
        /// The tool explained a failure; a key that is merely absent stays silent.
        pub(super) complained: bool,
    }

    /// Run the tool with the key, if any, on standard input and never as an argument.
    pub(super) fn run(
        tool: &Path,
        arguments: &[&str],
        input: Option<&str>,
        wait: Duration,
    ) -> Result<ToolAnswer, CredentialError> {
        let mut child = Command::new(tool)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| CredentialError::Unavailable)?;
        if let Some(mut pipe) = child.stdin.take() {
            // A tool that ended early closes the pipe; its exit status tells the reason.
            let _ = pipe.write_all(input.unwrap_or_default().as_bytes());
        }
        let deadline = Instant::now() + wait;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CredentialError::Refused);
                }
            }
        };
        let mut output = Vec::new();
        let mut complaint = Vec::new();
        if let Some(pipe) = child.stdout.take() {
            let _ = pipe.take(MAX_FILE_BYTES).read_to_end(&mut output);
        }
        if let Some(pipe) = child.stderr.take() {
            let _ = pipe.take(MAX_FILE_BYTES).read_to_end(&mut complaint);
        }
        Ok(ToolAnswer {
            success: status.success(),
            output,
            complained: !complaint.is_empty(),
        })
    }

    fn call(
        action: &[&str],
        name: &CredentialName,
        input: Option<&str>,
    ) -> Result<ToolAnswer, CredentialError> {
        let tool = TOOLS
            .iter()
            .map(Path::new)
            .find(|path| path.is_file())
            .ok_or(CredentialError::Unavailable)?;
        let mut arguments = action.to_vec();
        arguments.extend(["service", SERVICE, "account", &name.0]);
        run(tool, &arguments, input, WAIT)
    }

    impl CredentialStore for SystemStore {
        fn save(&self, name: &CredentialName, secret: &Secret) -> Result<(), CredentialError> {
            let answer = call(
                &["store", "--label=Aigent Hive cloud sync"],
                name,
                Some(secret.expose()),
            )?;
            if answer.success {
                Ok(())
            } else {
                Err(CredentialError::Unavailable)
            }
        }

        fn load(&self, name: &CredentialName) -> Result<Option<Secret>, CredentialError> {
            let answer = call(&["lookup"], name, None)?;
            match (answer.success, answer.complained) {
                (true, _) if !answer.output.is_empty() => String::from_utf8(answer.output)
                    .map(|value| Some(Secret::new(value)))
                    .map_err(|_| CredentialError::Invalid),
                (true, _) | (false, false) => Ok(None),
                (false, true) => Err(CredentialError::Unavailable),
            }
        }

        fn remove(&self, name: &CredentialName) -> Result<(), CredentialError> {
            let answer = call(&["clear"], name, None)?;
            if answer.success || !answer.complained {
                Ok(())
            } else {
                Err(CredentialError::Unavailable)
            }
        }
    }

    /// Keys in files only the owner may read. The caller must have told the user first.
    pub(crate) struct OwnerFileStore {
        folder: PathBuf,
    }

    impl OwnerFileStore {
        /// The name marks the one call site: after the user agreed to a file.
        pub(crate) fn after_consent(user_root: &Path) -> Self {
            Self {
                folder: user_root.join(".hive/runtime/cloud/keys"),
            }
        }

        fn path(&self, name: &CredentialName) -> PathBuf {
            let digest = hive_core::sha256_digest(name.0.as_bytes());
            self.folder.join(digest.trim_start_matches("sha256:"))
        }
    }

    impl CredentialStore for OwnerFileStore {
        fn save(&self, name: &CredentialName, secret: &Secret) -> Result<(), CredentialError> {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.folder)
                .map_err(|_| CredentialError::Refused)?;
            let folder =
                fs::symlink_metadata(&self.folder).map_err(|_| CredentialError::Refused)?;
            if !folder.is_dir() || folder.permissions().mode() & 0o077 != 0 {
                return Err(CredentialError::Refused);
            }
            let path = self.path(name);
            let draft = path.with_extension(format!("{}.new", std::process::id()));
            let written = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&draft)
                .and_then(|mut file| {
                    file.write_all(secret.expose().as_bytes())?;
                    file.sync_all()
                })
                .and_then(|()| fs::rename(&draft, &path));
            if written.is_err() {
                let _ = fs::remove_file(&draft);
                return Err(CredentialError::Refused);
            }
            Ok(())
        }

        fn load(&self, name: &CredentialName) -> Result<Option<Secret>, CredentialError> {
            let path = self.path(name);
            let details = match fs::symlink_metadata(&path) {
                Ok(details) => details,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err(CredentialError::Refused),
            };
            // A link, a shared file or an oversized file is not what Hive wrote.
            if !details.is_file()
                || details.permissions().mode() & 0o077 != 0
                || details.len() > MAX_FILE_BYTES
            {
                return Err(CredentialError::Invalid);
            }
            fs::read_to_string(&path)
                .map(|value| Some(Secret::new(value)))
                .map_err(|_| CredentialError::Refused)
        }

        fn remove(&self, name: &CredentialName) -> Result<(), CredentialError> {
            match fs::remove_file(self.path(name)) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                Err(_) => Err(CredentialError::Refused),
            }
        }
    }
}

#[cfg(test)]
#[path = "credential_tests.rs"]
mod tests;
