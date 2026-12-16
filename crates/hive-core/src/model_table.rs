//! Signed model table, receiving side (OV170-156).
//!
//! An installed Hive fetches the signed table published by `model-table-publish.yml` (OV170-155)
//! and checks it before use. The table says which model each role uses on each host; Skills read
//! only the answer of `hive roster models`, never a model name of their own.
//!
//! Trust works in two layers. The recovery key, whose public half is built into the executable,
//! signs the trust document (`trust.json`): the trust epoch, the publishing keys and the revoked
//! keys. A publishing key signs `manifest.json`, which names the table bytes by SHA-256. Nothing
//! is parsed before its signature over the exact received bytes passes, and packages are ordered
//! by the pair (trust epoch, serial), so a leaked publishing key cannot outrank a newer trust
//! epoch. The rules match the reference verifier `verify_package` in
//! `scripts/model_table_publish.py`.

pub mod select;
pub mod store;
#[cfg(test)]
mod tests;

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// npm package that carries the signed table.
pub const PACKAGE_NAME: &str = "aigent-hive-model-table";
/// Only the `version` field of this document is used; nothing else in it is trusted.
pub const REGISTRY_LATEST_URL: &str = "https://registry.npmjs.org/aigent-hive-model-table/latest";
/// File host for one exact package version. unpkg serves exact versions without a redirect;
/// ranges and tags redirect, which the transport refuses.
pub const FILE_URL_PREFIX: &str = "https://unpkg.com/aigent-hive-model-table@";
/// Size limit for every downloaded or cached file.
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// Files fetched and cached for one package version.
pub const PACKAGE_FILES: [&str; 5] = [
    TABLE_FILE,
    MANIFEST_FILE,
    MANIFEST_SIG_FILE,
    TRUST_FILE,
    TRUST_SIG_FILE,
];
pub const TABLE_FILE: &str = "model-tiers.toml";
pub const MANIFEST_FILE: &str = "manifest.json";
pub const MANIFEST_SIG_FILE: &str = "manifest.json.sig";
pub const TRUST_FILE: &str = "trust.json";
pub const TRUST_SIG_FILE: &str = "trust.json.sig";
const MANIFEST_SCHEMA: &str = "hive.model-table.manifest/v1";
const TRUST_SCHEMA: &str = "hive.model-table.trust/v1";
const RECOVERY_SCHEMA: &str = "hive.model-table.recovery-key/v1";
/// Table format this Hive reads. Another value is refused and the current table is kept.
pub const TABLE_SCHEMA_VERSION: u32 = 1;
/// Days a table stays in use after its `expires` date, with a warning.
pub const EXPIRY_GRACE_DAYS: i64 = 14;

/// Exact URL of one package file for one exact version.
#[must_use]
pub fn file_url(version: &str, file: &str) -> String {
    format!("{FILE_URL_PREFIX}{version}/{file}")
}

/// `<trust_epoch>.0.<serial>`, the published package version.
#[must_use]
pub fn package_version(trust_epoch: u64, serial: u64) -> String {
    format!("{trust_epoch}.0.{serial}")
}

/// Parse `<epoch>.0.<serial>` with positive numbers and no leading zeros.
#[must_use]
pub fn parse_package_version(version: &str) -> Option<(u64, u64)> {
    let mut parts = version.split('.');
    let (epoch, zero, serial) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || zero != "0" {
        return None;
    }
    let number = |text: &str| -> Option<u64> {
        if text.is_empty()
            || text.len() > 9
            || text.starts_with('0')
            || !text.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        text.parse().ok()
    };
    Some((number(epoch)?, number(serial)?))
}

#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

/// Days since 1970-01-01 for a strict `YYYY-MM-DD` date.
#[must_use]
pub fn parse_day(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let field = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = &text[range];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, day) = (field(0..4)?, field(5..7)?, field(8..10)?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if day < 1 || day > days_in_month {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// A verification failure. Every message names what was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rejected(pub String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn reject<T>(message: impl Into<String>) -> Result<T, Rejected> {
    Err(Rejected(message.into()))
}

fn decode_b64(text: &[u8], size: usize, what: &str) -> Result<Vec<u8>, Rejected> {
    let text = std::str::from_utf8(text)
        .map_err(|_| Rejected(format!("{what} is not ASCII base64")))?
        .trim();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| Rejected(format!("{what} is not valid base64")))?;
    if raw.len() != size {
        return reject(format!(
            "{what} must decode to {size} bytes, got {}",
            raw.len()
        ));
    }
    Ok(raw)
}

fn verify_signature(public: &[u8; 32], message: &[u8], signature: &[u8]) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(public) else {
        return false;
    };
    let Ok(signature) = Signature::from_slice(signature) else {
        return false;
    };
    key.verify_strict(message, &signature).is_ok()
}

/// Recovery public key and the trust document built into this executable.
#[derive(Clone, Debug)]
pub struct TrustRoot {
    pub recovery_key_id: String,
    pub recovery_public: [u8; 32],
    pub trust: Vec<u8>,
    pub trust_sig: Vec<u8>,
}

#[derive(Deserialize)]
struct RecoveryKeyFile {
    schema: String,
    key_id: String,
    public_key: String,
}

impl TrustRoot {
    /// Build the root from `recovery-key.json`, `trust.json` and `trust.json.sig`; the trust
    /// document must verify under that recovery key.
    /// # Errors
    /// Any malformed file or a trust document the recovery key did not sign.
    pub fn from_files(recovery: &[u8], trust: &[u8], trust_sig: &[u8]) -> Result<Self, Rejected> {
        let file: RecoveryKeyFile = serde_json::from_slice(recovery)
            .map_err(|e| Rejected(format!("recovery-key.json is invalid: {e}")))?;
        if file.schema != RECOVERY_SCHEMA {
            return reject(format!(
                "recovery-key.json schema must be {RECOVERY_SCHEMA}"
            ));
        }
        let public = decode_b64(file.public_key.as_bytes(), 32, "recovery public_key")?;
        let root = Self {
            recovery_key_id: file.key_id,
            recovery_public: public.try_into().map_err(|_| Rejected("key size".into()))?,
            trust: trust.to_vec(),
            trust_sig: trust_sig.to_vec(),
        };
        root.verify_trust(trust, trust_sig)?;
        Ok(root)
    }

    /// Accept a trust document only when the recovery key signed these exact bytes.
    /// # Errors
    /// A signature by any other key, or a malformed document.
    pub fn verify_trust(&self, bytes: &[u8], sig: &[u8]) -> Result<TrustDoc, Rejected> {
        let signature = decode_b64(sig, 64, "trust.json.sig")?;
        if !verify_signature(&self.recovery_public, bytes, &signature) {
            return reject(
                "trust.json is not signed by the recovery key; publishing keys cannot change trust",
            );
        }
        let doc = TrustDoc::parse(bytes)?;
        if doc.recovery_key_id != self.recovery_key_id {
            return reject("trust.json names a different recovery key");
        }
        Ok(doc)
    }

    /// The built-in trust document, verified.
    /// # Errors
    /// Never for a root built by [`TrustRoot::from_files`].
    pub fn builtin_trust(&self) -> Result<TrustDoc, Rejected> {
        self.verify_trust(&self.trust, &self.trust_sig)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct SigningKey {
    pub key_id: String,
    pub public_key: String,
    pub status: String,
}

/// Parsed trust document. Unknown fields are ignored.
#[derive(Clone, Debug, Deserialize)]
pub struct TrustDoc {
    pub schema: String,
    pub trust_epoch: u64,
    pub min_serial: u64,
    pub issued: String,
    pub expires: String,
    pub recovery_key_id: String,
    pub signing_keys: Vec<SigningKey>,
    pub revoked_key_ids: Vec<String>,
}

impl TrustDoc {
    fn parse(bytes: &[u8]) -> Result<Self, Rejected> {
        let doc: Self = serde_json::from_slice(bytes)
            .map_err(|e| Rejected(format!("trust.json is invalid: {e}")))?;
        if doc.schema != TRUST_SCHEMA {
            return reject(format!("trust.json schema must be {TRUST_SCHEMA}"));
        }
        if doc.trust_epoch < 1 || doc.min_serial < 1 {
            return reject("trust.json trust_epoch and min_serial must be positive");
        }
        let (Some(issued), Some(expires)) = (parse_day(&doc.issued), parse_day(&doc.expires))
        else {
            return reject("trust.json dates must be YYYY-MM-DD");
        };
        if expires <= issued {
            return reject("trust.json expires must be after issued");
        }
        if doc.signing_keys.is_empty() {
            return reject("trust.json signing_keys must not be empty");
        }
        let mut seen = Vec::new();
        for key in &doc.signing_keys {
            if seen.contains(&key.key_id) || doc.revoked_key_ids.contains(&key.key_id) {
                return reject(format!(
                    "trust.json key {} is repeated or revoked",
                    key.key_id
                ));
            }
            if !matches!(key.status.as_str(), "active" | "standby") {
                return reject(format!(
                    "trust.json key {} status must be active or standby",
                    key.key_id
                ));
            }
            decode_b64(key.public_key.as_bytes(), 32, "trust signing key")?;
            seen.push(key.key_id.clone());
        }
        Ok(doc)
    }

    fn public_key(&self, key_id: &str) -> Option<[u8; 32]> {
        if self.revoked_key_ids.iter().any(|k| k == key_id) {
            return None;
        }
        let key = self.signing_keys.iter().find(|k| k.key_id == key_id)?;
        decode_b64(key.public_key.as_bytes(), 32, "key")
            .ok()?
            .try_into()
            .ok()
    }
}

/// Signed manifest fields. Read only after its signature passed.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Manifest {
    pub schema: String,
    pub package: String,
    pub version: String,
    pub trust_epoch: u64,
    pub serial: u64,
    pub published: String,
    pub expires: String,
    pub key_id: String,
    pub table_sha256: String,
    pub source_commit: String,
    pub workflow_sha256: String,
}

/// Role row of the table: tier and effort, no model names.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RoleTier {
    pub tier: u8,
    pub effort: String,
    #[serde(default)]
    pub escalate: Option<Box<RoleTier>>,
}

/// Worker difficulty adjustment.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Difficulty {
    pub tier_shift: u8,
    #[serde(default)]
    pub effort: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct HostModel {
    pub tier: u8,
    pub name: String,
    pub model: String,
    #[serde(default)]
    pub alias: Option<String>,
    pub efforts: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct HostTable {
    pub provider: String,
    #[serde(default)]
    pub spawn_id: Option<String>,
    #[serde(default)]
    pub id_template: Option<String>,
    #[serde(default)]
    pub id_verified: Option<bool>,
    #[serde(default)]
    pub models: Vec<HostModel>,
}

/// The parsed table. Unknown fields are ignored and no field is ever executed.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ModelTable {
    pub schema_version: u32,
    pub serial: u64,
    pub published: String,
    pub expires: String,
    pub key_id: String,
    pub roles: BTreeMap<String, RoleTier>,
    #[serde(default)]
    pub difficulty: BTreeMap<String, Difficulty>,
    #[serde(default)]
    pub hosts: BTreeMap<String, HostTable>,
}

/// Effort levels from lowest to highest.
pub const EFFORTS: [&str; 6] = ["low", "medium", "high", "xhigh", "max", "ultra"];

impl ModelTable {
    /// Parse table bytes.
    /// # Errors
    /// Invalid TOML, an unknown `schema_version` or a missing role.
    pub fn parse(bytes: &[u8]) -> Result<Self, Rejected> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| Rejected("model-tiers.toml is not UTF-8".into()))?;
        let schema: toml::Value =
            toml::from_str(text).map_err(|e| Rejected(format!("model-tiers.toml: {e}")))?;
        if schema
            .get("schema_version")
            .and_then(toml::Value::as_integer)
            != Some(i64::from(TABLE_SCHEMA_VERSION))
        {
            return reject(
                "model-tiers.toml has an unknown schema_version; the current table is kept",
            );
        }
        let table: Self =
            toml::from_str(text).map_err(|e| Rejected(format!("model-tiers.toml: {e}")))?;
        for role in ["orchestrator", "worker", "advisor"] {
            if !table.roles.contains_key(role) {
                return reject(format!("model-tiers.toml [roles] lacks {role}"));
            }
        }
        let known = |effort: &str| EFFORTS.contains(&effort);
        let role_efforts = table.roles.values().flat_map(|r| {
            std::iter::once(r.effort.as_str()).chain(r.escalate.iter().map(|e| e.effort.as_str()))
        });
        let model_efforts = table.hosts.values().flat_map(|h| {
            h.models
                .iter()
                .flat_map(|m| m.efforts.iter().map(String::as_str))
        });
        let difficulty_efforts = table
            .difficulty
            .values()
            .filter_map(|d| d.effort.as_deref());
        if let Some(bad) = role_efforts
            .chain(model_efforts)
            .chain(difficulty_efforts)
            .find(|e| !known(e))
        {
            return reject(format!("model-tiers.toml names unknown effort {bad}"));
        }
        if parse_day(&table.published).is_none() || parse_day(&table.expires).is_none() {
            return reject("model-tiers.toml dates must be YYYY-MM-DD");
        }
        Ok(table)
    }
}

/// The exact bytes of one package, as downloaded or cached.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PackageFiles {
    pub table: Vec<u8>,
    pub manifest: Vec<u8>,
    pub manifest_sig: Vec<u8>,
    pub trust: Vec<u8>,
    pub trust_sig: Vec<u8>,
}

impl PackageFiles {
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        Some(match name {
            TABLE_FILE => &self.table,
            MANIFEST_FILE => &self.manifest,
            MANIFEST_SIG_FILE => &self.manifest_sig,
            TRUST_FILE => &self.trust,
            TRUST_SIG_FILE => &self.trust_sig,
            _ => return None,
        })
    }

    pub fn set(&mut self, name: &str, bytes: Vec<u8>) {
        match name {
            TABLE_FILE => self.table = bytes,
            MANIFEST_FILE => self.manifest = bytes,
            MANIFEST_SIG_FILE => self.manifest_sig = bytes,
            TRUST_FILE => self.trust = bytes,
            TRUST_SIG_FILE => self.trust_sig = bytes,
            _ => {}
        }
    }
}

/// What the receiver already accepted, used to refuse rollbacks.
#[derive(Clone, Debug, Default)]
pub struct Accepted {
    /// The highest trust document accepted so far (built-in or stored), exact bytes.
    pub trust: Option<Vec<u8>>,
    /// Highest (trust epoch, serial) and its table fingerprint.
    pub pair: Option<(u64, u64, String)>,
}

/// A package whose every check passed.
#[derive(Clone, Debug)]
pub struct Verified {
    pub files: PackageFiles,
    pub manifest: Manifest,
    pub table: ModelTable,
    pub trust: TrustDoc,
    pub trust_epoch: u64,
    pub serial: u64,
    pub version: String,
    pub table_sha256: String,
}

impl Verified {
    #[must_use]
    pub fn pair(&self) -> (u64, u64) {
        (self.trust_epoch, self.serial)
    }
}

/// Checks a package against the built-in root and the accepted state.
pub struct Verifier<'a> {
    pub root: &'a TrustRoot,
    pub accepted: &'a Accepted,
    /// The version that was requested, when downloading.
    pub expected_version: Option<&'a str>,
    /// Today as days since 1970-01-01; an expired trust document is refused when set.
    pub today: Option<i64>,
}

impl Verifier<'_> {
    /// Verify every rule. Nothing is parsed before its signature over the exact bytes passes.
    /// # Errors
    /// The first rule the package breaks.
    pub fn verify(&self, files: PackageFiles) -> Result<Verified, Rejected> {
        for name in PACKAGE_FILES {
            let size = files.get(name).map_or(0, <[u8]>::len);
            if size == 0 {
                return reject(format!("package is missing {name}"));
            }
            if size > MAX_FILE_BYTES {
                return reject(format!("{name} is larger than {MAX_FILE_BYTES} bytes"));
            }
        }
        let trust = self.accept_trust(&files.trust, &files.trust_sig)?;
        let signature = decode_b64(&files.manifest_sig, 64, "manifest.json.sig")?;
        let signer = trust
            .signing_keys
            .iter()
            .filter_map(|key| Some((key.key_id.clone(), trust.public_key(&key.key_id)?)))
            .find(|(_, public)| verify_signature(public, &files.manifest, &signature))
            .map(|(key_id, _)| key_id);
        let Some(signer) = signer else {
            return reject(format!(
                "manifest.json is not signed over these exact bytes by a key of trust epoch {}",
                trust.trust_epoch
            ));
        };
        let manifest: Manifest = serde_json::from_slice(&files.manifest)
            .map_err(|e| Rejected(format!("manifest.json is invalid: {e}")))?;
        if manifest.key_id != signer {
            return reject("manifest.json key_id differs from the key that signed it");
        }
        if manifest.schema != MANIFEST_SCHEMA {
            return reject("manifest.json schema is not supported");
        }
        if manifest.package != PACKAGE_NAME {
            return reject("manifest.json package name does not match");
        }
        if manifest.trust_epoch != trust.trust_epoch {
            return reject("manifest.json trust epoch differs from the trust document");
        }
        if manifest.serial < trust.min_serial {
            return reject("manifest.json serial is below the trust document's minimum serial");
        }
        let version = package_version(manifest.trust_epoch, manifest.serial);
        if manifest.version != version {
            return reject("manifest.json version is not <trust_epoch>.0.<serial>");
        }
        if self.expected_version.is_some_and(|v| v != version) {
            return reject("manifest.json version differs from the requested version");
        }
        let table_sha256 = sha256_hex(&files.table);
        if manifest.table_sha256 != table_sha256 {
            return reject("model-tiers.toml fingerprint differs from manifest.json");
        }
        let table = ModelTable::parse(&files.table)?;
        if table.serial != manifest.serial
            || table.published != manifest.published
            || table.expires != manifest.expires
        {
            return reject("model-tiers.toml release fields differ from manifest.json");
        }
        if table.key_id != manifest.key_id {
            return reject("model-tiers.toml key_id differs from manifest.json");
        }
        if manifest.source_commit.len() != 40
            || !manifest
                .source_commit
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return reject("manifest.json source_commit is not a commit SHA");
        }
        if let Some(today) = self.today {
            if parse_day(&trust.expires).is_some_and(|expires| expires < today) {
                return reject("trust.json has expired; the recovery key must sign a new one");
            }
        }
        if let Some((epoch, serial, sha)) = &self.accepted.pair {
            let candidate = (manifest.trust_epoch, manifest.serial);
            if candidate < (*epoch, *serial) {
                return reject(format!(
                    "package {version} is older than the accepted {}",
                    package_version(*epoch, *serial)
                ));
            }
            if candidate == (*epoch, *serial) && *sha != table_sha256 {
                return reject(
                    "same (trust epoch, serial) as the accepted table with a different fingerprint",
                );
            }
        }
        Ok(Verified {
            trust_epoch: manifest.trust_epoch,
            serial: manifest.serial,
            version,
            table_sha256,
            files,
            manifest,
            table,
            trust,
        })
    }

    /// The package's trust document must be signed by the recovery key and must not be older
    /// than the newest one accepted; the same epoch must carry the same bytes.
    fn accept_trust(&self, bytes: &[u8], sig: &[u8]) -> Result<TrustDoc, Rejected> {
        let new = self.root.verify_trust(bytes, sig)?;
        let builtin = self.root.builtin_trust()?;
        let mut current = (builtin.trust_epoch, self.root.trust.clone());
        if let Some(stored) = &self.accepted.trust {
            if let Ok(doc) = TrustDoc::parse(stored) {
                if doc.trust_epoch > current.0 {
                    current = (doc.trust_epoch, stored.clone());
                }
            }
        }
        if new.trust_epoch < current.0 {
            return reject(format!(
                "trust.json epoch {} is lower than the accepted epoch {}",
                new.trust_epoch, current.0
            ));
        }
        if new.trust_epoch == current.0 && bytes != current.1.as_slice() {
            return reject("a different trust.json with the same trust epoch is refused");
        }
        Ok(new)
    }
}
