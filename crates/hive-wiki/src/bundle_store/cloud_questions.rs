//! The conflicts of cloud sync that only the user can settle (OV170-275).
//!
//! `cloud_sync` keeps every open conflict in the saved state. This module turns them into
//! questions with the text of both sides and carries an answer out on this computer. It opens no
//! connection: the next sync sends the result.
//!
//! One kind has no conflicting file: two computers gave the same claim key different facts. Each
//! fact is a file of its own, so both arrive everywhere and both count as current.

use super::cloud_apply::{cloud_forgotten_pages, cloud_local_files};
use super::{
    checked_portable_claim, checked_portable_page, parse_portable_payload_path, rag_error,
};
use crate::cloud_sync::{
    is_held_mark, is_shared_path, CloudConflict, CloudConflictKind, CloudDecision, CloudState,
};
use crate::rag::{
    is_kept_here, plan_remember_published, AssertionStatus, CanonicalClaim, RememberRequest,
};
use crate::store::RagStore;
use crate::WikiError;
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What the two sides disagree about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudQuestionKind {
    /// Two computers recorded different facts under one claim key.
    SameTopic,
    /// The same page or claim was changed in different ways.
    BothChanged,
    /// Kept or changed here, deleted on another computer.
    DeletedInCloud,
    /// Deleted here, changed on another computer.
    DeletedHere,
    /// The same claim belongs to another collection on another computer.
    OtherPlace,
    /// Forgotten pages of another computer are still in use here.
    ForgottenPage,
}

/// An answer the user can give.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudAnswer {
    /// Use what this computer has.
    ThisComputer,
    /// Use what the cloud has.
    Cloud,
    /// Keep both texts.
    Both,
}

/// One side of a question. No text means that this side deleted it.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct CloudQuestionSide {
    /// The fact or the page text.
    pub text: Option<String>,
    /// Subject of a claim.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The claim was already replaced; the newer fact when it is known here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// Day the claim was recorded, when it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded_on: Option<String>,
    /// The claim is marked "keep only on this computer".
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stays_here: bool,
}

/// One open question.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CloudQuestion {
    /// Changes when either side changes, so an answer never fits another content.
    pub id: String,
    /// What the sides disagree about.
    pub kind: CloudQuestionKind,
    /// Page name or claim key.
    pub name: String,
    /// This computer.
    pub here: CloudQuestionSide,
    /// The cloud.
    pub cloud: CloudQuestionSide,
    /// Answers that work for this question.
    pub answers: Vec<CloudAnswer>,
    /// Portable paths: the conflicting file, or both claims of a shared key (here, cloud).
    pub paths: Vec<String>,
}

/// Every open question, in a stable order. `arrived` names the claims that came from the cloud.
///
/// # Errors
///
/// Returns an error for an unsafe user root or invalid canonical files.
pub fn cloud_questions(
    user_root: &Path,
    state: &CloudState,
    arrived: &BTreeSet<String>,
) -> Result<Vec<CloudQuestion>, WikiError> {
    let claims = load_claims(user_root)?;
    // Saved values of projects stay, but nothing about them is asked: no answer could end it.
    let arrived = &shared_only(arrived);
    let conflicts = || {
        state
            .conflicts
            .iter()
            .filter(|(path, conflict)| is_shared_path(path) && !is_held_mark(path, conflict))
    };
    let mut questions = Vec::new();
    let mut asked = BTreeSet::new();
    for (here, cloud) in shared_keys(&claims, arrived) {
        asked.insert((here.collection_id.clone(), here.claim_key.clone()));
        questions.push(CloudQuestion {
            id: question_id(&[&here.claim_id, &here.digest, &cloud.claim_id, &cloud.digest]),
            kind: CloudQuestionKind::SameTopic,
            name: here.claim_key.clone(),
            here: claim_side(here, &claims),
            cloud: claim_side(cloud, &claims),
            answers: vec![
                CloudAnswer::ThisComputer,
                CloudAnswer::Cloud,
                CloudAnswer::Both,
            ],
            paths: vec![claim_path(here), claim_path(cloud)],
        });
    }
    let paths = conflicts()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    let files = if paths.is_empty() {
        BTreeMap::new()
    } else {
        cloud_local_files(user_root, &paths)?
    };
    let marked = claims
        .iter()
        .filter(|claim| is_kept_here(claim))
        .map(claim_path)
        .collect::<BTreeSet<_>>();
    // No answer could send or replace a marked claim, so nothing is asked about its file.
    for (path, conflict) in conflicts().filter(|(path, _)| !marked.contains(*path)) {
        let mine = files.get(path).map(Vec::as_slice);
        let (collection, leaf, _) = parse_portable_payload_path(path)?;
        let question = if leaf == "suppression.yml" {
            forgotten_question(user_root, path, conflict, state)?
        } else {
            Some(path_question(path, conflict, mine, &claims)?)
        };
        if let Some(question) = question {
            // The newer facts under this key are the real question; this older one follows it.
            if leaf == "Claims" && asked.contains(&(collection, question.name.clone())) {
                continue;
            }
            questions.push(question);
        }
    }
    Ok(questions)
}

fn shared_only(paths: &BTreeSet<String>) -> BTreeSet<String> {
    paths
        .iter()
        .filter(|path| is_shared_path(path))
        .cloned()
        .collect()
}

/// The claims from `arrived` that still share their key with another current claim.
///
/// # Errors
///
/// Returns an error for an unsafe user root or invalid canonical files.
pub fn cloud_shared_keys(
    user_root: &Path,
    arrived: &BTreeSet<String>,
) -> Result<BTreeSet<String>, WikiError> {
    let claims = load_claims(user_root)?;
    let arrived = &shared_only(arrived);
    let shared = shared_keys(&claims, arrived)
        .into_iter()
        .map(|(here, _)| (&here.collection_id, &here.claim_key))
        .collect::<BTreeSet<_>>();
    Ok(claims
        .iter()
        .filter(|claim| shared.contains(&(&claim.collection_id, &claim.claim_key)))
        .map(claim_path)
        .filter(|path| arrived.contains(path))
        .collect())
}

/// The decisions that carry `answer` out in the next comparison. Empty for
/// [`CloudQuestionKind::SameTopic`], which [`settle_same_topic`] answers.
#[must_use]
pub fn cloud_decisions(
    question: &CloudQuestion,
    answer: CloudAnswer,
) -> BTreeMap<String, CloudDecision> {
    if question.kind == CloudQuestionKind::SameTopic {
        return BTreeMap::new();
    }
    let decision = match answer {
        CloudAnswer::ThisComputer => CloudDecision::KeepLocal,
        CloudAnswer::Cloud => CloudDecision::UseCloud,
        CloudAnswer::Both => CloudDecision::KeepBoth,
    };
    question
        .paths
        .iter()
        .map(|path| (path.clone(), decision))
        .collect()
}

/// Leave one current fact under the shared key, or give the second fact a key of its own.
///
/// Both old claims are replaced by one new claim. Its identifier follows from the two old ones,
/// so two computers that give the same answer write the same claim.
///
/// # Errors
///
/// Returns an error when a claim changed since the question, or when the write fails.
pub fn settle_same_topic(
    user_root: &Path,
    question: &CloudQuestion,
    answer: CloudAnswer,
    published: &BTreeSet<String>,
) -> Result<Vec<String>, WikiError> {
    let store = RagStore::open(user_root)?;
    let revision = store.ensure_registry()?.generation + 1;
    let claims = store.load_canonical_snapshot(revision)?.claims;
    let find = |path: &String| claims.iter().find(|claim| claim_path(claim) == *path);
    let [here_path, cloud_path] = question.paths.as_slice() else {
        return Err(WikiError::InvalidInput(
            "this question is not about a shared key".to_owned(),
        ));
    };
    let (Some(here), Some(cloud)) = (find(here_path), find(cloud_path)) else {
        return Err(WikiError::Conflict(
            "the knowledge changed after the question; look at it again".to_owned(),
        ));
    };
    // Two facts stay: the marked one takes the new key, so the public one keeps its own and no
    // other computer receives the same text twice (OV170-428).
    if answer == CloudAnswer::Both && is_kept_here(here) != is_kept_here(cloud) {
        let marked = if is_kept_here(here) { here } else { cloud };
        return store.rekey_claim(&marked.claim_id, &free_key(&claims, marked));
    }
    let (keep, other) = match answer {
        CloudAnswer::ThisComputer => (here, cloud),
        // The same choice on every computer, whichever side is "here".
        CloudAnswer::Both if here.claim_id < cloud.claim_id => (here, cloud),
        CloudAnswer::Cloud | CloudAnswer::Both => (cloud, here),
    };
    let mut winner = request_from(keep);
    winner.supersedes = vec![here.claim_id.clone(), cloud.claim_id.clone()];
    let plan = |request| plan_remember_published(&claims, request, revision, published);
    let mut plans = vec![plan(&winner).map_err(rag_error)?];
    if answer == CloudAnswer::Both {
        let mut second = request_from(other);
        second.claim_key = free_key(&claims, other);
        plans.push(plan(&second).map_err(rag_error)?);
    }
    Ok(store.apply_remember_plans(&plans)?.changed_paths)
}

fn load_claims(user_root: &Path) -> Result<Vec<CanonicalClaim>, WikiError> {
    Ok(RagStore::open(user_root)?
        .load_canonical_snapshot(1)?
        .claims)
}

fn claim_path(claim: &CanonicalClaim) -> String {
    format!(
        ".hive/portable/collections/{}/Claims/{}.md",
        claim.collection_id, claim.claim_id
    )
}

fn is_current(claim: &CanonicalClaim) -> bool {
    claim.status != AssertionStatus::Superseded
        // A scanned claim is replaced only by its own review.
        && claim.scan_metadata.is_none()
        && claim
            .lifetime
            .as_ref()
            .is_none_or(|lifetime| lifetime.deprecated.is_none())
}

/// One pair per key: a claim of this computer and one that arrived with another fact.
fn shared_keys<'a>(
    claims: &'a [CanonicalClaim],
    arrived: &BTreeSet<String>,
) -> Vec<(&'a CanonicalClaim, &'a CanonicalClaim)> {
    if arrived.is_empty() {
        return Vec::new();
    }
    let mut keys = BTreeMap::<_, Vec<_>>::new();
    for claim in claims.iter().filter(|claim| is_current(claim)) {
        keys.entry((&claim.collection_id, &claim.claim_key))
            .or_default()
            .push(claim);
    }
    keys.into_values()
        .filter_map(|group| {
            let from_cloud = |claim: &&&CanonicalClaim| arrived.contains(&claim_path(claim));
            let here = *group.iter().find(|claim| !from_cloud(claim))?;
            let cloud = *group
                .iter()
                .filter(from_cloud)
                .find(|claim| claim.normalized_fact != here.normalized_fact)?;
            Some((here, cloud))
        })
        .collect()
}

/// The list of forgotten pages of another computer names pages that are in use here.
fn forgotten_question(
    user_root: &Path,
    path: &str,
    conflict: &CloudConflict,
    state: &CloudState,
) -> Result<Option<CloudQuestion>, WikiError> {
    let wiki = format!("{}Wiki/", path.trim_end_matches("suppression.yml"));
    // An open question about the page itself settles the list too.
    if state.conflicts.keys().any(|other| other.starts_with(&wiki)) {
        return Ok(None);
    }
    let paths = cloud_forgotten_pages(user_root, &wiki, &conflict.cloud.content)?;
    if paths.is_empty() {
        return Ok(None);
    }
    let names = paths
        .iter()
        .map(|page| page[wiki.len()..].trim_end_matches(".md"))
        .collect::<Vec<_>>();
    Ok(Some(CloudQuestion {
        id: question_id(&[path, &conflict.cloud.sha256, &names.join(",")]),
        kind: CloudQuestionKind::ForgottenPage,
        name: names.join(", "),
        here: CloudQuestionSide::default(),
        cloud: CloudQuestionSide::default(),
        answers: vec![CloudAnswer::ThisComputer],
        paths,
    }))
}

fn path_question(
    path: &str,
    conflict: &CloudConflict,
    mine: Option<&[u8]>,
    claims: &[CanonicalClaim],
) -> Result<CloudQuestion, WikiError> {
    use CloudAnswer::{Both, Cloud, ThisComputer};
    let (collection, _, file_name) = parse_portable_payload_path(path)?;
    let file_name = file_name
        .ok_or_else(|| WikiError::Verification(format!("unsupported conflict path: {path}")))?;
    let theirs = (!conflict.cloud.deleted).then_some(conflict.cloud.content.as_bytes());
    let claim = path.contains("/Claims/");
    let side = |bytes: Option<&[u8]>| -> Result<_, WikiError> {
        let Some(bytes) = bytes else {
            return Ok((None, CloudQuestionSide::default()));
        };
        if claim {
            let claim = checked_portable_claim(&collection, &file_name, bytes)?;
            return Ok((Some(claim.claim_key.clone()), claim_side(&claim, claims)));
        }
        let page = checked_portable_page(path, &file_name, bytes)?;
        let text = format!("{}\n\n{}", page.frontmatter.summary, page.body.trim());
        Ok((
            None,
            CloudQuestionSide {
                text: Some(text),
                ..CloudQuestionSide::default()
            },
        ))
    };
    let (my_key, here) = side(mine)?;
    let (their_key, cloud) = side(theirs)?;
    let (kind, answers) = match conflict.kind {
        CloudConflictKind::ClaimElsewhere => (CloudQuestionKind::OtherPlace, vec![ThisComputer]),
        _ if mine.is_none() => (CloudQuestionKind::DeletedHere, vec![Cloud, ThisComputer]),
        _ if theirs.is_none() => (CloudQuestionKind::DeletedInCloud, vec![ThisComputer, Cloud]),
        _ if claim => (CloudQuestionKind::BothChanged, vec![ThisComputer, Cloud]),
        _ => (
            CloudQuestionKind::BothChanged,
            vec![ThisComputer, Cloud, Both],
        ),
    };
    let digest = mine.map_or_else(|| "deleted".to_owned(), sha256_digest);
    Ok(CloudQuestion {
        id: question_id(&[path, &digest, &conflict.cloud.version.to_string()]),
        kind,
        name: my_key
            .or(their_key)
            .unwrap_or_else(|| file_name.trim_end_matches(".md").to_owned()),
        here,
        cloud,
        answers,
        paths: vec![path.to_owned()],
    })
}

fn claim_side(claim: &CanonicalClaim, claims: &[CanonicalClaim]) -> CloudQuestionSide {
    CloudQuestionSide {
        text: Some(claim.normalized_fact.clone()),
        subject: claim.subject.clone(),
        replaced_by: (claim.status == AssertionStatus::Superseded).then(|| {
            claims
                .iter()
                .find(|known| Some(&known.claim_id) == claim.replacement.as_ref())
                .map_or_else(String::new, |known| known.normalized_fact.clone())
        }),
        recorded_on: claim
            .lifetime
            .as_ref()
            .and_then(|lifetime| lifetime.recorded_at.as_deref())
            .and_then(|time| time.get(..10))
            .map(str::to_owned),
        stays_here: is_kept_here(claim),
    }
}

fn request_from(claim: &CanonicalClaim) -> RememberRequest {
    RememberRequest {
        collection_id: claim.collection_id.clone(),
        claim_key: claim.claim_key.clone(),
        claim_id: None,
        locator: claim.locator.clone(),
        kind: claim.kind,
        status: claim.status,
        visibility: claim.visibility,
        normalized_fact: claim.normalized_fact.clone(),
        subject: claim.subject.clone(),
        provenance: claim.provenance.clone(),
        sources: claim.sources.clone(),
        supersedes: Vec::new(),
        expected_active_digest: None,
        observed_at: claim.observed_at.clone(),
        verified_at: claim.verified_at.clone(),
        lifetime: claim.lifetime.clone(),
    }
}

/// `<key>-2`, or the next number no claim of the collection uses.
fn free_key(claims: &[CanonicalClaim], claim: &CanonicalClaim) -> String {
    let mut number = 2;
    loop {
        let key = format!("{}-{number}", claim.claim_key);
        if !claims
            .iter()
            .any(|known| known.collection_id == claim.collection_id && known.claim_key == key)
        {
            return key;
        }
        number += 1;
    }
}

fn question_id(parts: &[&str]) -> String {
    let digest = sha256_digest(parts.join("\n").as_bytes());
    format!("q-{}", &digest["sha256:".len()..][..12])
}

#[cfg(test)]
mod tests;
