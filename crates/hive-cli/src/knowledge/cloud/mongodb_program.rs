//! The separate MongoDB program: download, check and removal (OV170-285).
//!
//! The release builds the program first and puts its digest into the Hive binary it ships
//! with. So whoever trusts this Hive can check the program without a second signature, and a
//! program of another version never runs. Without it only MongoDB is missing from Hive.

use super::store::CloudError;
use super::supabase::transport_error;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Set by the release build; `None` in a developer build.
const EXPECTED: Option<&str> = option_env!("AIGENT_HIVE_CLOUD_MONGODB_SHA256");
const PACKAGE_VERSION: &str = env!("HIVE_PACKAGE_VERSION");
const NAME: &str = "hive-cloud-mongodb-";
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_mins(10);

/// The place of the program under one user root, and the digest it must have.
#[derive(Clone, Debug)]
pub(crate) struct MongodbProgram {
    folder: PathBuf,
    digest: Option<String>,
}

impl MongodbProgram {
    pub(crate) fn new(user_root: &Path) -> Self {
        Self::with_digest(user_root, EXPECTED)
    }

    pub(super) fn with_digest(user_root: &Path, digest: Option<&str>) -> Self {
        let digest = digest
            .filter(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()));
        Self {
            folder: user_root.join(".hive/runtime/cloud/programs"),
            digest: digest.map(str::to_ascii_lowercase),
        }
    }

    fn expected(&self) -> Result<(&str, PathBuf), CloudError> {
        let digest = self
            .digest
            .as_deref()
            .ok_or(CloudError::ProgramUnavailable)?;
        let name = format!("{NAME}{}{}", &digest[..16], std::env::consts::EXE_SUFFIX);
        Ok((digest, self.folder.join(name)))
    }

    /// The path of the program, after its whole content was compared with the digest. Called
    /// before every start.
    pub(crate) fn verified(&self) -> Result<PathBuf, CloudError> {
        let (digest, path) = self.expected()?;
        let details = match fs::symlink_metadata(&path) {
            Ok(details) => details,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(CloudError::ProgramMissing)
            }
            Err(_) => return Err(CloudError::ProgramFailed),
        };
        // A link or an oversized file is not what Hive stored.
        if !details.is_file() || details.len() > MAX_BYTES {
            return Err(CloudError::ProgramChanged);
        }
        let bytes = fs::read(&path).map_err(|_| CloudError::ProgramFailed)?;
        if has_digest(&bytes, digest) {
            Ok(path)
        } else {
            Err(CloudError::ProgramChanged)
        }
    }

    /// Download the program of this Hive version unless it is already here, then remove those
    /// of other versions. Only for people who chose MongoDB, and again after an update.
    pub(crate) fn install(
        &self,
        download: impl FnOnce(&str, u64) -> Result<Vec<u8>, CloudError>,
    ) -> Result<(), CloudError> {
        let (digest, path) = self.expected()?;
        if self.verified().is_err() {
            let bytes = download(&download_url()?, MAX_BYTES)?;
            if !has_digest(&bytes, digest) {
                return Err(CloudError::ProgramChanged);
            }
            self.store(&path, &bytes)
                .map_err(|_| CloudError::ProgramFailed)?;
            self.verified()?;
        }
        // An older program may still run on Windows. The next install removes it.
        let _ = self.clear(Some(&path));
        Ok(())
    }

    /// Remove every version of the program, for example when MongoDB is disconnected.
    pub(crate) fn remove(&self) -> Result<(), CloudError> {
        self.clear(None).map_err(|_| CloudError::ProgramFailed)
    }

    fn store(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let mut draft = tempfile::Builder::new()
            .prefix("download-")
            .tempfile_in(&self.folder)?;
        draft.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            draft
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))?;
        }
        draft.as_file().sync_all()?;
        draft.persist(path)?;
        Ok(())
    }

    fn clear(&self, keep: Option<&Path>) -> std::io::Result<()> {
        let entries = match fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut result = Ok(());
        for entry in entries {
            let entry = entry?;
            let ours = entry.file_name().to_string_lossy().starts_with(NAME);
            if ours && keep != Some(entry.path().as_path()) {
                result = result.and(fs::remove_file(entry.path()));
            }
        }
        result
    }
}

fn has_digest(bytes: &[u8], digest: &str) -> bool {
    hive_core::sha256_digest(bytes).strip_prefix("sha256:") == Some(digest)
}

/// Name of the file in the GitHub release, also used by `.github/workflows/release.yml`.
fn download_url() -> Result<String, CloudError> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("windows", "x86_64") => "win32-x64",
        _ => return Err(CloudError::ProgramUnavailable),
    };
    Ok(format!(
        "{}/releases/download/v{PACKAGE_VERSION}/aigent-hive-cloud-mongodb-{platform}-{PACKAGE_VERSION}{}",
        env!("CARGO_PKG_REPOSITORY"),
        std::env::consts::EXE_SUFFIX
    ))
}

/// GitHub answers with another address of its own. The digest, not the address, decides
/// whether the file is used.
pub(crate) fn download(url: &str, limit: u64) -> Result<Vec<u8>, CloudError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(3)
        .http_status_as_error(false)
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .user_agent(concat!("aigent-hive/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| transport_error(&error))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(CloudError::Service(status));
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|error| transport_error(&error))
}

#[cfg(test)]
#[path = "mongodb_program_tests.rs"]
mod tests;
