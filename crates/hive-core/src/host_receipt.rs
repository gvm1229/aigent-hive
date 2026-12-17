//! One validator for receipts a host hands back to Hive (OV170-042).
//!
//! A host receipt is a small JSON file naming what it answers for: a receipt kind, the scope it
//! belongs to (for the autonomous loop, the loop id), the duplicate-call key of the exact
//! iteration, the host that produced it and a fingerprint Hive can recompute from its own
//! records. A file that does not match Hive's records is refused, never trusted for its name or
//! for merely existing. The autonomous loop uses it first; judge and inbox receipts can move here
//! after 0.17.0.
use crate::sha256_digest;
use serde::{Deserialize, Serialize};

/// Current host-receipt schema version.
pub const HOST_RECEIPT_SCHEMA_VERSION: u32 = 1;
/// Largest receipt file Hive reads.
pub const MAX_HOST_RECEIPT_BYTES: usize = 16 * 1024;

/// A receipt as the host writes it.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HostReceipt {
    pub schema_version: u32,
    /// What the receipt answers for, such as `autonomous-loop-worker` or `autonomous-loop-cancel`.
    pub kind: String,
    /// The record the receipt belongs to, such as the loop id.
    pub scope_id: String,
    /// Duplicate-call key of the exact iteration or message.
    pub dedupe_key: String,
    /// `claude` or `codex`; Antigravity and Gemini never produce receipts.
    pub host: String,
    /// [`fingerprint`] over the fields above and Hive's own record digest.
    pub fingerprint: String,
}

/// What Hive's own records say the receipt must be.
#[derive(Debug, Clone, Copy)]
pub struct Expected<'a> {
    pub kind: &'a str,
    pub scope_id: &'a str,
    /// Digest of the Hive record the receipt binds to, such as the loop input digest.
    pub record_digest: &'a str,
    /// Duplicate-call keys that may still receive this receipt, each with its host.
    pub open: &'a [(&'a str, &'a str)],
}

/// The fingerprint a host copies from Hive's guidance into its receipt.
#[must_use]
pub fn fingerprint(
    kind: &str,
    scope_id: &str,
    record_digest: &str,
    dedupe_key: &str,
    host: &str,
) -> String {
    sha256_digest(
        format!("hive-host-receipt-v1\0{kind}\0{scope_id}\0{record_digest}\0{dedupe_key}\0{host}")
            .as_bytes(),
    )
}

/// Parse and check one receipt against Hive's records.
///
/// # Errors
///
/// Returns why the receipt was refused: oversized or malformed JSON, another schema, kind or
/// scope, a key that is not open, another host, or a fingerprint that does not match.
pub fn validate(bytes: &[u8], expected: &Expected<'_>) -> Result<HostReceipt, String> {
    if bytes.len() > MAX_HOST_RECEIPT_BYTES {
        return Err("receipt is too large".into());
    }
    let receipt: HostReceipt =
        serde_json::from_slice(bytes).map_err(|error| format!("receipt is not valid: {error}"))?;
    if receipt.schema_version != HOST_RECEIPT_SCHEMA_VERSION {
        return Err("receipt schema_version must be 1".into());
    }
    if receipt.kind != expected.kind {
        return Err(format!(
            "receipt kind {} is not {}",
            receipt.kind, expected.kind
        ));
    }
    if receipt.scope_id != expected.scope_id {
        return Err("receipt belongs to another record".into());
    }
    crate::automation_terms::refuse_automated(&receipt.host)?;
    let Some((_, host)) = expected
        .open
        .iter()
        .find(|(key, _)| *key == receipt.dedupe_key)
    else {
        return Err("receipt key does not match an iteration waiting for it".into());
    };
    if receipt.host != *host {
        return Err(format!(
            "receipt came from {}, but the iteration ran on {host}",
            receipt.host
        ));
    }
    let expected_fingerprint = fingerprint(
        &receipt.kind,
        &receipt.scope_id,
        expected.record_digest,
        &receipt.dedupe_key,
        &receipt.host,
    );
    if receipt.fingerprint != expected_fingerprint {
        return Err("receipt fingerprint does not match Hive's record".into());
    }
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(key: &str, host: &str, print: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1, "kind": "autonomous-loop-worker", "scope_id": "site",
            "dedupe_key": key, "host": host, "fingerprint": print,
        }))
        .unwrap()
    }

    #[test]
    fn only_receipts_matching_hive_records_pass() {
        let open = [("sha256:key", "codex")];
        let expected = Expected {
            kind: "autonomous-loop-worker",
            scope_id: "site",
            record_digest: "sha256:input",
            open: &open,
        };
        let good = fingerprint(
            "autonomous-loop-worker",
            "site",
            "sha256:input",
            "sha256:key",
            "codex",
        );
        validate(&receipt("sha256:key", "codex", &good), &expected).unwrap();
        for (bytes, reason) in [
            (b"anything at all".to_vec(), "not valid"),
            (receipt("sha256:other", "codex", &good), "waiting"),
            (receipt("sha256:key", "claude", &good), "ran on codex"),
            (
                receipt("sha256:key", "codex", "sha256:forged"),
                "fingerprint",
            ),
            (receipt("sha256:key", "gemini", &good), "Antigravity"),
            (vec![b' '; MAX_HOST_RECEIPT_BYTES + 1], "too large"),
        ] {
            let error = validate(&bytes, &expected).unwrap_err();
            assert!(error.contains(reason), "{reason}: {error}");
        }
    }
}
