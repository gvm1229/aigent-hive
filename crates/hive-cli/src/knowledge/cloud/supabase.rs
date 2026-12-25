//! Supabase over its HTTPS data API: its own database functions and nothing else.
//!
//! The only address is `https://<project>.supabase.co`. Redirects are refused, so the key
//! never travels to another server, and no error carries the key or a response body.

use super::credential::Secret;
use super::store::{CloudContents, CloudError, CloudProbe, CloudStore, Computer, PushOutcome};
use super::wire;
use hive_wiki::bundle_store::cloud_apply::CloudUpload;
use hive_wiki::cloud_sync::CloudItem;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Tables, functions and rights. The connect command sends it through the official CLI.
pub(crate) const INSTALL_SQL: &str =
    concat!(include_str!("schema.sql"), include_str!("supabase.sql"));

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(60);
/// A page holds about 8 MB of text; JSON escapes can make it several times larger.
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ERROR_BYTES: u64 = 16 * 1024;
const PROJECT_REF_LENGTH: usize = 20;
const MAX_KEY_LENGTH: usize = 512;

/// One Supabase project.
pub(crate) struct Supabase {
    base: String,
    key: Secret,
    computer_id: String,
    agent: ureq::Agent,
}

impl Supabase {
    /// `computer_id` is the random identifier of this computer, never its name.
    pub(crate) fn new(
        project_ref: &str,
        key: Secret,
        computer_id: String,
    ) -> Result<Self, CloudError> {
        if !valid_project_ref(project_ref) {
            return Err(CloudError::InvalidTarget);
        }
        let base = format!("https://{project_ref}.supabase.co");
        Self::with_base(base, key, computer_id, true, TIMEOUT)
    }

    fn with_base(
        base: String,
        key: Secret,
        computer_id: String,
        https_only: bool,
        timeout: Duration,
    ) -> Result<Self, CloudError> {
        if !valid_secret_key(key.expose()) {
            return Err(CloudError::Unauthorized);
        }
        let agent = ureq::Agent::config_builder()
            .https_only(https_only)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(timeout))
            .user_agent(concat!("aigent-hive/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Ok(Self {
            base,
            key,
            computer_id,
            agent,
        })
    }

    fn call<T: DeserializeOwned>(
        &self,
        function: &str,
        body: &impl Serialize,
    ) -> Result<T, CloudError> {
        let body = serde_json::to_vec(body).map_err(|_| CloudError::InvalidResponse)?;
        let mut response = self
            .agent
            .post(format!("{}/rest/v1/rpc/{function}", self.base))
            .header("apikey", self.key.expose())
            .header("content-type", "application/json")
            .send(&body[..])
            .map_err(|error| transport_error(&error))?;
        let status = response.status().as_u16();
        let wait = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        let ok = status == 200;
        let limit = if ok {
            MAX_RESPONSE_BYTES
        } else {
            MAX_ERROR_BYTES
        };
        let bytes = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|error| transport_error(&error));
        if !ok {
            return Err(status_error(status, wait, &bytes.unwrap_or_default()));
        }
        serde_json::from_slice(&bytes?).map_err(|_| CloudError::InvalidResponse)
    }
}

impl std::fmt::Debug for Supabase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Supabase { key: <hidden> }")
    }
}

impl CloudStore for Supabase {
    fn probe(&mut self) -> Result<CloudProbe, CloudError> {
        let answer = self.call("hive_probe", &serde_json::json!({}))?;
        wire::probe(answer)
    }

    fn push(&mut self, items: &[CloudUpload]) -> Result<Vec<PushOutcome>, CloudError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let sent = wire::changes(items, &self.computer_id)?;
        let answers = self.call("hive_push", &serde_json::json!({ "items": sent }))?;
        wire::outcomes(answers, items)
    }

    fn pull(&mut self, since: u64) -> Result<Vec<CloudItem>, CloudError> {
        wire::page(self.call("hive_pull", &serde_json::json!({ "since": since }))?)
    }

    fn seen(&mut self, os: &str, day: &str) -> Result<Vec<Computer>, CloudError> {
        let sent = serde_json::json!({ "computer": self.computer_id, "system": os, "day": day });
        self.call("hive_seen", &sent)
    }

    fn forget(&mut self, computer_id: &str) -> Result<(), CloudError> {
        self.call::<bool>(
            "hive_forget",
            &serde_json::json!({ "computer": computer_id }),
        )
        .map(|_| ())
    }

    fn contents(&mut self) -> Result<CloudContents, CloudError> {
        self.call("hive_survey", &serde_json::json!({}))
    }
}

fn valid_project_ref(value: &str) -> bool {
    value.len() == PROJECT_REF_LENGTH
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

/// Only the current secret key form; a publishable key could never work.
fn valid_secret_key(value: &str) -> bool {
    value.len() <= MAX_KEY_LENGTH
        && value.strip_prefix("sb_secret_").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
}

pub(super) fn transport_error(error: &ureq::Error) -> CloudError {
    match error {
        ureq::Error::Timeout(_) => CloudError::TimedOut,
        ureq::Error::BodyExceedsLimit(_) => CloudError::TooLarge,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => CloudError::Untrusted,
        ureq::Error::Io(error) if error.kind() == std::io::ErrorKind::TimedOut => {
            CloudError::TimedOut
        }
        // rustls reports a refused certificate as invalid data.
        ureq::Error::Io(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            CloudError::Untrusted
        }
        _ => CloudError::Offline,
    }
}

fn status_error(status: u16, wait: Option<u64>, body: &[u8]) -> CloudError {
    #[derive(Deserialize)]
    struct Problem {
        code: Option<String>,
    }
    match status {
        300..=399 => CloudError::Redirected,
        401 | 403 => CloudError::Unauthorized,
        // Supabase documents 402 for a restricted and 540 for a paused project.
        402 => CloudError::Restricted,
        540 => CloudError::Paused,
        404 => {
            let missing = serde_json::from_slice::<Problem>(body)
                .ok()
                .and_then(|problem| problem.code)
                .is_some_and(|code| matches!(code.as_str(), "PGRST202" | "42883" | "42P01"));
            if missing {
                CloudError::NotInstalled
            } else {
                CloudError::Service(status)
            }
        }
        408 | 504 | 544 => CloudError::TimedOut,
        413 => CloudError::TooLarge,
        429 => CloudError::RateLimited(wait),
        _ => CloudError::Service(status),
    }
}

#[cfg(test)]
#[path = "supabase_tests.rs"]
mod tests;
