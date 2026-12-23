//! Save-time checks for recorded facts (OV170-076 S5 and S18).
//!
//! S5 reports near-duplicate facts under other keys without blocking. S18 stops a rule-kind
//! record that may conflict with a stored rule, so a contradicting rule never enters the store
//! silently: the host shows the candidates and the user picks replace, merge, keep both, or
//! cancel. Every check is deterministic word arithmetic; no model call and no inference. The
//! candidates are only candidates: a paraphrase in other words or another language is missed.

use crate::rag::{korean_stem, search_tokens, CanonicalClaim, ClaimKind};
use crate::rag::{RememberRequest, RELEVANCE_STOPWORDS};
use crate::WikiError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// User-root file that remembers rule pairs the user kept both of, by claim key.
pub const RULE_COEXISTENCE_RELATIVE: &str = ".hive/config/rule-coexistence.json";
const MAX_COEXISTENCE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CoexistenceFile {
    schema_version: u32,
    pairs: Vec<[String; 2]>,
}

/// Rule pairs the user kept both of. A missing file means none.
///
/// # Errors
///
/// Returns an error for a linked, oversized or malformed file.
pub fn load_coexistence(user_root: &Path) -> Result<BTreeSet<(String, String)>, WikiError> {
    let path = user_root.join(RULE_COEXISTENCE_RELATIVE);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => {
            return Err(WikiError::Io(format!(
                "cannot inspect {RULE_COEXISTENCE_RELATIVE}: {error}"
            )))
        }
    };
    if !metadata.is_file() || metadata.len() > MAX_COEXISTENCE_BYTES {
        return Err(WikiError::InvalidInput(format!(
            "{RULE_COEXISTENCE_RELATIVE} must be a regular file of at most 1 MiB"
        )));
    }
    let bytes = std::fs::read(&path).map_err(|error| {
        WikiError::Io(format!("cannot read {RULE_COEXISTENCE_RELATIVE}: {error}"))
    })?;
    let file: CoexistenceFile = serde_json::from_slice(&bytes).map_err(|error| {
        WikiError::InvalidInput(format!("{RULE_COEXISTENCE_RELATIVE} is malformed: {error}"))
    })?;
    if file.schema_version != 1 {
        return Err(WikiError::InvalidInput(format!(
            "{RULE_COEXISTENCE_RELATIVE} schema_version must be 1"
        )));
    }
    Ok(file
        .pairs
        .iter()
        .map(|[left, right]| coexistence_pair(left, right))
        .collect())
}

/// Add rule pairs the user kept both of; returns whether the file changed.
///
/// # Errors
///
/// Returns an error when the existing file is unreadable or the write fails.
pub fn record_coexistence(user_root: &Path, pairs: &[(String, String)]) -> Result<bool, WikiError> {
    let mut all = load_coexistence(user_root)?;
    let before = all.len();
    all.extend(
        pairs
            .iter()
            .map(|(left, right)| coexistence_pair(left, right)),
    );
    if all.len() == before {
        return Ok(false);
    }
    let file = CoexistenceFile {
        schema_version: 1,
        pairs: all.into_iter().map(|(left, right)| [left, right]).collect(),
    };
    let mut bytes = serde_json::to_vec_pretty(&file)
        .map_err(|error| WikiError::Io(format!("cannot encode rule pairs: {error}")))?;
    bytes.push(b'\n');
    crate::write_atomic(&user_root.join(RULE_COEXISTENCE_RELATIVE), &bytes)
}

/// Word overlap (Jaccard, per mille) that marks a near duplicate (decision 4: 0.8).
pub const SIMILAR_OVERLAP_PERMILLE: u16 = 800;
/// Overlap that, with a value difference, marks an opposite rule outside the same subject.
pub const OPPOSITE_OVERLAP_PERMILLE: u16 = 300;
/// Most near duplicates or rule conflict candidates reported for one fact.
pub const CANDIDATE_LIMIT: usize = 5;

/// Words that make a preference, convention, decision or workflow a rule ("always", "never").
const RULE_WORDS: &[&str] = &[
    "always",
    "never",
    "must",
    "do not",
    "don't",
    "only",
    "forbid",
    "prohibit",
    "require",
    "without asking",
    "항상",
    "절대",
    "금지",
    "반드시",
    "필수",
    "말 것",
    "하지 마",
    "하지 않",
    "묻지 않",
];
/// Rule words that also match their inflected forms.
const RULE_STEMS: &[&str] = &["forbid", "prohibit", "require"];
const NEGATION_TOKENS: &[&str] = &[
    "not", "never", "no", "don't", "dont", "without", "nor", "cannot", "can't",
];
const NEGATION_FRAGMENTS: &[&str] = &["않", "못", "금지", "말 것", "없이", "하지 마", "안 "];
const EXCEPTION_FRAGMENTS: &[&str] = &["except", "unless", "예외", "단,", "단 "];

/// A stored fact under another key that says nearly the same thing (S5).
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SimilarClaim {
    /// Stored claim ID.
    pub claim_id: String,
    /// Stored current-truth key.
    pub claim_key: String,
    /// Stored fact.
    pub fact: String,
    /// Word overlap with the new fact, per mille.
    pub overlap_permille: u16,
    /// Numbers or negation differ, so the two may disagree rather than repeat.
    pub value_difference: bool,
}

/// Why a stored rule was offered as a conflict candidate (S18).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum RuleConflictReason {
    /// Same subject, reported only next to a wording reason (decision 31).
    SameSubject,
    /// Shared words with a different number or negation.
    Opposite,
    /// Nearly the same rule under another key.
    NearDuplicate,
    /// The new record only states an exception to the stored rule.
    ExceptionOnly,
}

/// One stored rule the new rule may conflict with (S18).
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RuleConflict {
    /// Stored claim ID.
    pub claim_id: String,
    /// Stored current-truth key.
    pub claim_key: String,
    /// Stored rule text, so the host can quote it instead of a number.
    pub fact: String,
    /// Stored subject, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Why this rule was offered.
    pub reasons: Vec<RuleConflictReason>,
    /// An opposite or exception-only pair: the most likely real conflict.
    pub likely_conflict: bool,
    /// Word overlap with the new rule, per mille.
    pub overlap_permille: u16,
}

fn comparison_words(text: &str) -> BTreeSet<String> {
    search_tokens(text)
        .into_iter()
        .filter(|token| !RELEVANCE_STOPWORDS.contains(&token.as_str()))
        .map(|token| korean_stem(&token).unwrap_or(token))
        .filter(|token| !RELEVANCE_STOPWORDS.contains(&token.as_str()))
        .collect()
}

pub(crate) fn numbers(text: &str) -> BTreeSet<String> {
    search_tokens(text)
        .into_iter()
        .filter(|token| token.chars().any(|character| character.is_ascii_digit()))
        .collect()
}

/// Whether the text carries an odd number of negations, so "never … without asking" reads as
/// the opposite of "always … without asking".
pub(crate) fn negated(text: &str) -> bool {
    let lower = text.to_lowercase();
    let tokens = search_tokens(&lower)
        .iter()
        .filter(|token| NEGATION_TOKENS.contains(&token.as_str()))
        .count();
    let contractions = lower.matches("n't").count();
    let fragments = NEGATION_FRAGMENTS
        .iter()
        .map(|fragment| lower.matches(fragment).count())
        .sum::<usize>();
    (tokens + contractions + fragments) % 2 == 1
}

pub(crate) fn overlap(left: &BTreeSet<String>, right: &BTreeSet<String>) -> (u16, usize) {
    let shared = left.intersection(right).count();
    let union = left.union(right).count();
    if union == 0 {
        return (0, 0);
    }
    let permille = u16::try_from(shared * 1000 / union).unwrap_or(1000);
    (permille, shared)
}

fn values_differ(left: &str, right: &str) -> bool {
    numbers(left) != numbers(right) || negated(left) != negated(right)
}

fn active_in<'a>(
    existing: &'a [CanonicalClaim],
    collection_id: &'a str,
    claim_key: &'a str,
) -> impl Iterator<Item = &'a CanonicalClaim> {
    existing.iter().filter(move |claim| {
        claim.collection_id == collection_id
            && !crate::rag::is_retired(claim)
            && claim.claim_key != claim_key
    })
}

/// Whether numbers or negation differ between two texts (S8 contradiction candidates).
#[must_use]
pub fn values_differ_pub(left: &str, right: &str) -> bool {
    values_differ(left, right)
}

/// Word overlap (Jaccard) of two texts, per mille.
#[must_use]
pub fn overlap_permille(left: &str, right: &str) -> u16 {
    overlap(&comparison_words(left), &comparison_words(right)).0
}

/// Distinct meaningful words two texts share (Korean stems folded), for deterministic matching.
#[must_use]
pub fn shared_meaningful_words(left: &str, right: &str) -> usize {
    overlap(&comparison_words(left), &comparison_words(right)).1
}

/// Whether two texts say nearly the same thing with the same numbers and negation (S6).
#[must_use]
pub fn near_duplicate(left: &str, right: &str) -> bool {
    near_duplicate_words(
        &comparison_words(left),
        left,
        &comparison_words(right),
        right,
    )
}

/// The meaningful word set used by the duplicate checks, computed once per text.
pub(crate) fn word_set(text: &str) -> BTreeSet<String> {
    comparison_words(text)
}

/// [`near_duplicate`] with precomputed word sets.
pub(crate) fn near_duplicate_words(
    left_words: &BTreeSet<String>,
    left: &str,
    right_words: &BTreeSet<String>,
    right: &str,
) -> bool {
    overlap(left_words, right_words).0 >= SIMILAR_OVERLAP_PERMILLE && !values_differ(left, right)
}

/// Near-duplicate facts under other keys of the same collection (S5). Never blocks.
#[must_use]
pub fn similar_claims(
    existing: &[CanonicalClaim],
    collection_id: &str,
    claim_key: &str,
    fact: &str,
) -> Vec<SimilarClaim> {
    let wanted = comparison_words(fact);
    let mut similar = active_in(existing, collection_id, claim_key)
        .filter_map(|claim| {
            let (permille, _) = overlap(&wanted, &comparison_words(&claim.normalized_fact));
            (permille >= SIMILAR_OVERLAP_PERMILLE).then(|| SimilarClaim {
                claim_id: claim.claim_id.clone(),
                claim_key: claim.claim_key.clone(),
                fact: claim.normalized_fact.clone(),
                overlap_permille: permille,
                value_difference: values_differ(fact, &claim.normalized_fact),
            })
        })
        .collect::<Vec<_>>();
    similar.sort_by(|left, right| {
        right
            .overlap_permille
            .cmp(&left.overlap_permille)
            .then_with(|| left.claim_id.cmp(&right.claim_id))
    });
    similar.truncate(CANDIDATE_LIMIT);
    similar
}

fn rule_kind(kind: ClaimKind) -> bool {
    matches!(
        kind,
        ClaimKind::Preference | ClaimKind::Convention | ClaimKind::Decision | ClaimKind::Workflow
    )
}

/// Whether a record is a rule the save-time gate checks: a rule kind with a rule word.
#[must_use]
pub fn is_rule_record(kind: ClaimKind, fact: &str) -> bool {
    if !rule_kind(kind) {
        return false;
    }
    let lower = fact.to_lowercase();
    let tokens = search_tokens(&lower);
    RULE_WORDS.iter().any(|word| {
        // A single English word must match a whole word (`only` is not `commonly`); a stem such
        // as `require` also matches its forms (`requires`, `required`).
        if word
            .chars()
            .all(|character| character.is_ascii_alphabetic())
        {
            tokens.iter().any(|token| {
                token == word || (RULE_STEMS.contains(word) && token.starts_with(word))
            })
        } else {
            lower.contains(word)
        }
    })
}

/// One rule as the user saw it when keeping both: its key and the digest of its exact text. A
/// later change to either rule's text makes the pair unknown again, so it is asked again.
#[must_use]
pub fn rule_identity(claim_key: &str, fact: &str) -> String {
    format!(
        "{claim_key}#{}",
        hive_core::sha256_digest(fact.trim().as_bytes())
    )
}

/// The order-independent key of two rule identities the user said may both stay.
#[must_use]
pub fn coexistence_pair(left: &str, right: &str) -> (String, String) {
    if left <= right {
        (left.to_owned(), right.to_owned())
    } else {
        (right.to_owned(), left.to_owned())
    }
}

/// Stored rules that may conflict with a new rule record (S18).
///
/// Only a rule record is checked, and only against stored rule records of the same collection
/// under other keys. A pair the user already kept both of is skipped. Candidates: every rule of
/// an opposite rule (shared words with a different number or negation; a shared subject lowers
/// the overlap it needs), a near duplicate, and a stored rule the new record only makes an
/// exception to. A shared subject alone is never a candidate (decision 31).
#[must_use]
pub fn rule_conflicts(
    existing: &[CanonicalClaim],
    request: &RememberRequest,
    coexisting: &BTreeSet<(String, String)>,
) -> Vec<RuleConflict> {
    rule_conflicts_counted(existing, request, coexisting).0
}

/// [`rule_conflicts`] plus how many further candidates the limit left out.
#[must_use]
pub fn rule_conflicts_counted(
    existing: &[CanonicalClaim],
    request: &RememberRequest,
    coexisting: &BTreeSet<(String, String)>,
) -> (Vec<RuleConflict>, usize) {
    if !is_rule_record(request.kind, &request.normalized_fact) {
        return (Vec::new(), 0);
    }
    let own = rule_identity(&request.claim_key, &request.normalized_fact);
    let wanted = comparison_words(&request.normalized_fact);
    let lower = request.normalized_fact.to_lowercase();
    let exception = EXCEPTION_FRAGMENTS
        .iter()
        .any(|fragment| lower.contains(fragment));
    let mut conflicts = active_in(existing, &request.collection_id, &request.claim_key)
        .filter(|claim| !request.supersedes.contains(&claim.claim_id))
        .filter(|claim| is_rule_record(claim.kind, &claim.normalized_fact))
        .filter(|claim| {
            !coexisting.contains(&coexistence_pair(
                &own,
                &rule_identity(&claim.claim_key, &claim.normalized_fact),
            ))
        })
        .filter_map(|claim| {
            let (permille, shared) = overlap(&wanted, &comparison_words(&claim.normalized_fact));
            let same_subject = request.subject.is_some() && claim.subject == request.subject;
            let mut reasons = Vec::new();
            if same_subject {
                reasons.push(RuleConflictReason::SameSubject);
            }
            if shared >= 2
                && (same_subject || permille >= OPPOSITE_OVERLAP_PERMILLE)
                && values_differ(&request.normalized_fact, &claim.normalized_fact)
            {
                reasons.push(RuleConflictReason::Opposite);
            }
            if permille >= SIMILAR_OVERLAP_PERMILLE {
                reasons.push(RuleConflictReason::NearDuplicate);
            }
            if exception && shared >= 2 {
                reasons.push(RuleConflictReason::ExceptionOnly);
            }
            // A shared subject label alone never blocks (decision 31): the wording has to
            // overlap the stored rule on the same point. The label still lowers the overlap an
            // opposite rule needs and is reported next to the real reason.
            let wording = reasons
                .iter()
                .any(|reason| *reason != RuleConflictReason::SameSubject);
            wording.then(|| RuleConflict {
                claim_id: claim.claim_id.clone(),
                claim_key: claim.claim_key.clone(),
                fact: claim.normalized_fact.clone(),
                subject: claim.subject.clone(),
                likely_conflict: reasons.iter().any(|reason| {
                    matches!(
                        reason,
                        RuleConflictReason::Opposite | RuleConflictReason::ExceptionOnly
                    )
                }),
                reasons,
                overlap_permille: permille,
            })
        })
        .collect::<Vec<_>>();
    conflicts.sort_by(|left, right| {
        right
            .likely_conflict
            .cmp(&left.likely_conflict)
            .then_with(|| right.overlap_permille.cmp(&left.overlap_permille))
            .then_with(|| left.claim_id.cmp(&right.claim_id))
    });
    let omitted = conflicts.len().saturating_sub(CANDIDATE_LIMIT);
    conflicts.truncate(CANDIDATE_LIMIT);
    (conflicts, omitted)
}

/// What the user chose for one conflict candidate.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RuleConflictChoice {
    /// Record the new rule under the stored rule's key, replacing it.
    Replace,
    /// Record the merged sentence under the stored rule's key, replacing it.
    Merge,
    /// Not a real conflict: keep both and never ask about this pair again.
    KeepBoth,
}

/// A parsed `--rule-conflict` decision.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum RuleConflictDecision {
    /// Record nothing.
    Cancel,
    /// One choice per candidate key; `None` key means "every candidate".
    Choices(Vec<(RuleConflictChoice, Option<String>)>),
}

/// Parse `cancel`, `keep-both`, `replace`, `merge`, or a comma list such as
/// `replace:<key>,keep-both:<key>`.
///
/// # Errors
///
/// Returns a message for an unknown choice, an empty key or a misplaced `cancel`.
pub fn parse_rule_conflict_decision(value: &str) -> Result<RuleConflictDecision, String> {
    let value = value.trim();
    if value == "cancel" {
        return Ok(RuleConflictDecision::Cancel);
    }
    let mut choices = Vec::new();
    for part in value.split(',') {
        let (choice, key) = match part.trim().split_once(':') {
            Some((choice, key)) => (choice.trim(), Some(key.trim().to_owned())),
            None => (part.trim(), None),
        };
        let choice = match choice {
            "replace" => RuleConflictChoice::Replace,
            "merge" => RuleConflictChoice::Merge,
            "keep-both" => RuleConflictChoice::KeepBoth,
            "cancel" => return Err("`cancel` cannot be combined with other choices".to_owned()),
            other => {
                return Err(format!(
                "unknown rule conflict choice `{other}`; use replace, merge, keep-both or cancel"
            ))
            }
        };
        if key.as_deref() == Some("") {
            return Err("a rule conflict choice names an empty claim key".to_owned());
        }
        choices.push((choice, key));
    }
    Ok(RuleConflictDecision::Choices(choices))
}

/// How a decision resolves the current candidates.
#[derive(Debug, Clone, Eq, PartialEq, Default)]
pub struct RuleConflictResolution {
    /// Stored key the new rule is recorded under (replace or merge), if any.
    pub replace_key: Option<String>,
    /// Whether the replacement is a merged sentence.
    pub merged: bool,
    /// Stored keys the user kept both of.
    pub keep_both: Vec<String>,
}

/// Apply a decision to the current candidates.
///
/// # Errors
///
/// Returns a message when the decision leaves a candidate undecided, names a key that is not
/// a candidate, or replaces more than one rule (one record can replace only one key).
pub fn resolve_rule_conflicts(
    conflicts: &[RuleConflict],
    choices: &[(RuleConflictChoice, Option<String>)],
) -> Result<RuleConflictResolution, String> {
    let keys = conflicts
        .iter()
        .map(|conflict| conflict.claim_key.clone())
        .collect::<BTreeSet<_>>();
    let mut resolution = RuleConflictResolution::default();
    let mut decided = BTreeSet::new();
    for (choice, key) in choices {
        let targets = match key {
            Some(key) if keys.contains(key) => vec![key.clone()],
            Some(key) => {
                return Err(format!(
                    "`{key}` is not one of the conflicting rules; choose from: {}",
                    keys.iter().cloned().collect::<Vec<_>>().join(", ")
                ))
            }
            None => keys.iter().cloned().collect(),
        };
        for target in targets {
            if !decided.insert(target.clone()) {
                return Err(format!("`{target}` has more than one choice"));
            }
            match choice {
                RuleConflictChoice::KeepBoth => resolution.keep_both.push(target),
                RuleConflictChoice::Replace | RuleConflictChoice::Merge => {
                    if resolution.replace_key.is_some() {
                        return Err(
                            "one record can replace or merge into only one stored rule; keep the others with keep-both:<key>"
                                .to_owned(),
                        );
                    }
                    resolution.merged = *choice == RuleConflictChoice::Merge;
                    resolution.replace_key = Some(target);
                }
            }
        }
    }
    let undecided = keys.difference(&decided).cloned().collect::<Vec<_>>();
    if !undecided.is_empty() {
        return Err(format!(
            "no choice for conflicting rule(s): {}",
            undecided.join(", ")
        ));
    }
    Ok(resolution)
}
