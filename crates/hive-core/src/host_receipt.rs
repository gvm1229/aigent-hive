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
    /// Task of a parallel loop iteration (OV170-159). Absent for single-mode receipts, whose
    /// bytes and fingerprint stay exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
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
    /// Duplicate-call keys (and parallel task ids) that may still receive this receipt.
    pub open: &'a [OpenReceipt<'a>],
}

/// One receipt Hive is still waiting for: an iteration key, its task in a parallel iteration,
/// and the host that runs it.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct OpenReceipt<'a> {
    pub dedupe_key: &'a str,
    pub task_id: Option<&'a str>,
    pub host: &'a str,
}

/// The fingerprint a host copies from Hive's guidance into its receipt. `task_id` is appended
/// last and only when present, so a single-mode receipt computes the same bytes as before
/// (OV170-159).
#[must_use]
pub fn fingerprint(
    kind: &str,
    scope_id: &str,
    record_digest: &str,
    dedupe_key: &str,
    host: &str,
    task_id: Option<&str>,
) -> String {
    let mut input =
        format!("hive-host-receipt-v1\0{kind}\0{scope_id}\0{record_digest}\0{dedupe_key}\0{host}");
    if let Some(task_id) = task_id {
        input.push('\0');
        input.push_str(task_id);
    }
    sha256_digest(input.as_bytes())
}

/// Fingerprint of a bundle receipt: the digest of the per-task fingerprint list, sorted by task
/// id, so one iteration-level receipt binds every task receipt it summarizes (OV170-159).
#[must_use]
pub fn bundle_fingerprint(tasks: &[(&str, &str)]) -> String {
    let mut sorted = tasks.to_vec();
    sorted.sort_unstable();
    let mut input = String::from("hive-host-receipt-bundle-v1");
    for (task_id, fingerprint) in sorted {
        input.push('\0');
        input.push_str(task_id);
        input.push('\0');
        input.push_str(fingerprint);
    }
    sha256_digest(input.as_bytes())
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
    let for_key: Vec<&OpenReceipt<'_>> = expected
        .open
        .iter()
        .filter(|open| open.dedupe_key == receipt.dedupe_key)
        .collect();
    if for_key.is_empty() {
        return Err("receipt key does not match an iteration waiting for it".into());
    }
    let Some(open) = for_key
        .iter()
        .find(|open| open.task_id == receipt.task_id.as_deref())
    else {
        return Err(if receipt.task_id.is_none() {
            "receipt needs the task id of a parallel task waiting for it".into()
        } else {
            "receipt task does not match a task waiting for it".into()
        });
    };
    if receipt.host != open.host {
        return Err(format!(
            "receipt came from {}, but the iteration ran on {}",
            receipt.host, open.host
        ));
    }
    let expected_fingerprint = fingerprint(
        &receipt.kind,
        &receipt.scope_id,
        expected.record_digest,
        &receipt.dedupe_key,
        &receipt.host,
        receipt.task_id.as_deref(),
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
        let open = [OpenReceipt {
            dedupe_key: "sha256:key",
            task_id: None,
            host: "codex",
        }];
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
            None,
        );
        // Single-mode bytes are unchanged by the optional task id (OV170-159).
        assert_eq!(
            good,
            sha256_digest(
                b"hive-host-receipt-v1\0autonomous-loop-worker\0site\0sha256:input\0sha256:key\0codex"
            )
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

    #[test]
    fn parallel_receipts_need_their_task_id() {
        let open = [
            OpenReceipt {
                dedupe_key: "sha256:key",
                task_id: Some("task-a"),
                host: "claude",
            },
            OpenReceipt {
                dedupe_key: "sha256:key",
                task_id: Some("task-b"),
                host: "claude",
            },
        ];
        let expected = Expected {
            kind: "autonomous-loop-worker",
            scope_id: "site",
            record_digest: "sha256:input",
            open: &open,
        };
        let print = |task: Option<&str>| {
            fingerprint(
                "autonomous-loop-worker",
                "site",
                "sha256:input",
                "sha256:key",
                "claude",
                task,
            )
        };
        let with_task = |task: &str, print: &str| {
            serde_json::to_vec(&serde_json::json!({
                "schema_version": 1, "kind": "autonomous-loop-worker", "scope_id": "site",
                "dedupe_key": "sha256:key", "host": "claude", "task_id": task,
                "fingerprint": print,
            }))
            .unwrap()
        };
        let checked = validate(&with_task("task-a", &print(Some("task-a"))), &expected).unwrap();
        assert_eq!(checked.task_id.as_deref(), Some("task-a"));
        assert_ne!(print(Some("task-a")), print(None));
        for (bytes, reason) in [
            (
                receipt("sha256:key", "claude", &print(None)),
                "needs the task id",
            ),
            (
                with_task("task-c", &print(Some("task-c"))),
                "does not match a task",
            ),
            (with_task("task-b", &print(Some("task-a"))), "fingerprint"),
        ] {
            let error = validate(&bytes, &expected).unwrap_err();
            assert!(error.contains(reason), "{reason}: {error}");
        }
        let bundle = bundle_fingerprint(&[("task-b", "sha256:b"), ("task-a", "sha256:a")]);
        assert_eq!(
            bundle,
            bundle_fingerprint(&[("task-a", "sha256:a"), ("task-b", "sha256:b")])
        );
        assert_ne!(bundle, bundle_fingerprint(&[("task-a", "sha256:a")]));
    }
}
