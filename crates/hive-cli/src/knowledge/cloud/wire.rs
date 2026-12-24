//! The JSON that the database functions take and answer, the same for every Postgres provider.

use super::store::{CloudError, CloudProbe, PushOutcome, MAX_BATCH_ITEMS};
use hive_wiki::bundle_store::cloud_apply::CloudUpload;
use hive_wiki::cloud_sync::CloudItem;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub(super) struct PushItem<'a> {
    path: &'a str,
    collection_id: &'a str,
    content: &'a str,
    sha256: &'a str,
    base_version: u64,
    deleted: bool,
    computer_id: &'a str,
}

#[derive(Deserialize)]
pub(super) struct PushAnswer {
    path: String,
    status: String,
    version: Option<u64>,
}

// Unknown fields are accepted: later versions may only add columns.
#[derive(Deserialize)]
pub(super) struct ProbeAnswer {
    schema_version: u32,
    min_client_schema: u32,
    last_version: u64,
    database_bytes: u64,
}

#[derive(Deserialize)]
pub(super) struct PullAnswer {
    path: String,
    collection_id: String,
    content: String,
    sha256: String,
    version: u64,
    deleted: bool,
}

/// The function answers null when its state row is gone.
pub(super) fn probe(answer: Option<ProbeAnswer>) -> Result<CloudProbe, CloudError> {
    let answer = answer.ok_or(CloudError::NotInstalled)?;
    Ok(CloudProbe {
        schema_version: answer.schema_version,
        min_client_schema: answer.min_client_schema,
        last_version: answer.last_version,
        database_bytes: answer.database_bytes,
    })
}

pub(super) fn changes<'a>(
    items: &'a [CloudUpload],
    computer_id: &'a str,
) -> Result<Vec<PushItem<'a>>, CloudError> {
    if items.len() > MAX_BATCH_ITEMS {
        return Err(CloudError::TooLarge);
    }
    Ok(items
        .iter()
        .map(|item| PushItem {
            path: &item.path,
            collection_id: &item.collection_id,
            content: &item.content,
            sha256: &item.sha256,
            base_version: item.base_version,
            deleted: item.deleted,
            computer_id,
        })
        .collect())
}

/// Refuse an answer that does not match the sent changes one by one.
pub(super) fn outcomes(
    answers: Vec<PushAnswer>,
    items: &[CloudUpload],
) -> Result<Vec<PushOutcome>, CloudError> {
    if answers.len() != items.len() {
        return Err(CloudError::InvalidResponse);
    }
    answers
        .into_iter()
        .zip(items)
        .map(
            |(answer, item)| match (answer.status.as_str(), answer.version) {
                _ if answer.path != item.path => Err(CloudError::InvalidResponse),
                ("stored", Some(version)) if version > item.base_version => {
                    Ok(PushOutcome::Stored(version))
                }
                ("conflict", _) => Ok(PushOutcome::Conflict),
                _ => Err(CloudError::InvalidResponse),
            },
        )
        .collect()
}

pub(super) fn page(rows: Vec<PullAnswer>) -> Result<Vec<CloudItem>, CloudError> {
    if rows.len() > MAX_BATCH_ITEMS {
        return Err(CloudError::InvalidResponse);
    }
    Ok(rows
        .into_iter()
        .map(|row| CloudItem {
            path: row.path,
            collection_id: row.collection_id,
            content: row.content,
            sha256: row.sha256,
            version: row.version,
            deleted: row.deleted,
        })
        .collect())
}
