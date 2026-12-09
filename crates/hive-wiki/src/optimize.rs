//! Read-only knowledge optimization plan (OV170-076 S8).
//!
//! The plan is the "one decision table" of the memory-rot article: what is duplicated, what may
//! contradict, what points at things that no longer exist, what has ended, what can be read
//! again from the project, what only records a deletion, and how the store is organized. Every
//! finding is a deterministic candidate; nothing is changed. A finding is `safe` only when no
//! judgment is needed (an exact duplicate or an ended temporary instruction); everything else
//! is `review`.

use crate::rag::{AssertionStatus, CanonicalClaim, RagVisibility};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Word overlap, per mille, a same-subject pair needs to be a contradiction candidate.
pub const SAME_SUBJECT_OVERLAP_PERMILLE: u16 = 150;
/// Subject size above which the plan suggests splitting it (decision table, S11).
pub const OVERSIZED_SUBJECT: usize = 12;
const TOMBSTONE_WORDS: &[&str] = &[
    "deleted",
    "removed",
    "no longer",
    "was dropped",
    "삭제함",
    "삭제했",
    "제거함",
    "제거했",
    "더 이상 안",
    "더는 안",
];
const ONE_TIME_WORDS: &[&str] = &[
    "today only",
    "this time only",
    "just this once",
    "for now",
    "오늘만",
    "이번만",
    "당분간",
];

/// Inputs that do not live in the claims.
#[derive(Debug, Clone, Default)]
pub struct PlanContext {
    /// Day the plan is evaluated on, `YYYY-MM-DD`.
    pub as_of: String,
    /// Last day that has ended in every time zone (the day before `as_of`). End and review
    /// dates before it count as passed, the same rule lookups use (decision 6-1).
    pub cutoff: String,
    /// Target folder whose paths are checked directly, when a target was given.
    pub target: Option<std::path::PathBuf>,
    /// Collection of the target folder: only its claims are about the target's paths.
    pub target_collection: Option<String>,
    /// Whether the document text was cut at its byte limit.
    pub documents_truncated: bool,
    /// First words of the commands the running `hive` accepts.
    pub hive_commands: BTreeSet<String>,
    /// Normalized text of the target's documents, for "can be read again" checks.
    pub documents_text: Option<String>,
    /// Day counting of retrievals started on this PC (S11), when it has.
    pub usage_started: Option<String>,
    /// Last retrieval day per claim ID (S11).
    pub last_used: BTreeMap<String, String>,
    /// Claims not retrieved since before this day are reconfirmation candidates (S11).
    pub unused_before: Option<String>,
    /// The project catalog, for rehome proposals and project rot links (cross-project PR-C).
    pub catalog: CatalogView,
}

/// One catalog project as the plan sees it (cross-project PR-C).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogProject {
    /// Collection id of the project's knowledge.
    pub collection_id: String,
    /// Shown name: the first alias, or the folder name.
    pub name: String,
    /// Names a fact or prompt may mention: aliases, the shown name and folder names.
    pub names: Vec<String>,
    /// No recorded folder of the project exists any more.
    pub folder_missing: bool,
    /// Evidence files the stored project card lists that are gone from the folder.
    pub missing_sources: Vec<String>,
}

/// What the plan knows about the project catalog (cross-project PR-C).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CatalogView {
    /// Not looked at: no project findings at all.
    #[default]
    NotChecked,
    /// There is no catalog; the reason is reported and findings that need a project are skipped.
    Unavailable(String),
    /// The catalog projects, and every other collection the registry knows (user root, imports).
    Known {
        /// Catalog projects.
        projects: Vec<CatalogProject>,
        /// Registry collections that are not catalog projects.
        other_collections: BTreeSet<String>,
    },
}

/// The catalog projects `text` mentions by a name only that project has, as whole words and
/// ignoring case (Korean particles may follow a Hangul name), each with the first such name it
/// was mentioned by. A name two projects share, or one shorter than an alias may be (3
/// characters, 2 with Hangul), never counts.
#[must_use]
pub fn mentioned_projects<'a>(
    text: &str,
    projects: &'a [CatalogProject],
) -> Vec<(&'a CatalogProject, &'a str)> {
    let mut owners: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for (index, project) in projects.iter().enumerate() {
        for name in &project.names {
            if crate::collection::validate_catalog_alias(name).is_ok() {
                owners
                    .entry(crate::collection::folded_alias(name.trim()))
                    .or_default()
                    .insert(index);
            }
        }
    }
    let mut found = BTreeMap::new();
    for (index, project) in projects.iter().enumerate() {
        for name in &project.names {
            let unique = owners
                .get(&crate::collection::folded_alias(name.trim()))
                .is_some_and(|owner| owner.len() == 1);
            if unique && crate::collection::mentions_alias(text, name) {
                found.entry(index).or_insert(name.trim());
            }
        }
    }
    found
        .into_iter()
        .map(|(index, name)| (&projects[index], name))
        .collect()
}

/// How much judgment a finding needs.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum Grade {
    /// No judgment needed; the S9/S10 apply step may act without a review file.
    Safe,
    /// A person or host decides.
    Review,
}

/// One finding of the optimization plan.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// Finding class, such as `exact-duplicate` or `dead-reference`.
    pub kind: String,
    /// Required judgment.
    pub grade: Grade,
    /// Claim IDs involved, the kept one first for duplicates.
    pub claim_ids: Vec<String>,
    /// Claim keys in the same order.
    pub claim_keys: Vec<String>,
    /// File locations (`path:line`) for findings outside Hive knowledge (S15).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<String>,
    /// Short reason, such as the missing path or the end date.
    pub detail: String,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// Store size numbers.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    /// Active claims.
    pub active_claims: usize,
    /// UTF-8 bytes of active facts.
    pub active_fact_bytes: usize,
    /// Superseded claims kept for history.
    pub superseded_claims: usize,
    /// Deprecated claims kept for history (S9).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub deprecated_claims: usize,
    /// Active claims without a subject.
    pub unsubjected_claims: usize,
}

/// The whole read-only plan.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OptimizePlan {
    /// Evaluation day.
    pub as_of: String,
    /// References that could not be checked (another collection's paths, no target).
    #[serde(default)]
    pub unverifiable_references: usize,
    /// Whether the document check read only part of the target's documents.
    #[serde(default)]
    pub documents_truncated: bool,
    /// Findings, `safe` first, then by kind and claim ID.
    pub findings: Vec<Finding>,
    /// Count per finding kind.
    pub counts: BTreeMap<String, usize>,
    /// Store size numbers.
    pub volume: Volume,
    /// Review findings gathered into groups that share a claim, most likely real conflicts
    /// first (decision 30): all are asked in one round, a group at a time.
    #[serde(default)]
    pub groups: Vec<ReviewGroup>,
    /// Why findings that need the project catalog were skipped, when they were (PR-C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_checks_skipped: Option<String>,
}

/// Review findings that touch the same claims, asked together (decision 30).
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReviewGroup {
    /// Positions in `findings`, in plan order.
    pub findings: Vec<usize>,
    /// Every claim ID the group touches, sorted.
    pub claim_ids: Vec<String>,
    /// Kind of the most likely real conflict in the group; groups are ordered by it.
    pub lead_kind: String,
}

/// Rank of a review kind: lower is more likely a real conflict the user must settle.
fn conflict_rank(kind: &str) -> usize {
    const ORDER: &[&str] = &[
        "rule-conflict-always-read",
        "rule-conflict",
        "rule-conflict-knowledge",
        "contradiction-candidate",
        "rule-approval-scope",
        "near-duplicate",
        "exact-duplicate",
        "broken-supersede-chain",
        "dead-reference",
        "review-due",
        "possibly-temporary",
        "readable-from-project",
        "rehome",
        "project-folder-missing",
        "orphan-project-facts",
        "project-card-source-missing",
        "rule-group",
        "unused",
        "subject-spelling",
        "oversized-subject",
        "unsubjected",
    ];
    ORDER
        .iter()
        .position(|known| *known == kind)
        .unwrap_or(ORDER.len())
}

/// Root of `index` in the union-find forest, halving paths on the way.
fn root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

/// Review kinds that never link to other findings.
const STANDALONE_KINDS: &[&str] = &[
    "project-folder-missing",
    "orphan-project-facts",
    "project-card-source-missing",
    "rule-group",
    "subject-spelling",
    "oversized-subject",
    "unsubjected",
];

/// Gather the review findings into groups linked by shared claim IDs (or, for findings
/// outside Hive knowledge, shared file locations) and order them most likely conflict first,
/// then larger groups, then plan order.
#[must_use]
pub fn review_groups(findings: &[Finding]) -> Vec<ReviewGroup> {
    let review = findings
        .iter()
        .enumerate()
        .filter(|(_, finding)| finding.grade == Grade::Review)
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut parent = (0..findings.len()).collect::<Vec<_>>();
    let mut owner = BTreeMap::<&str, usize>::new();
    for &index in &review {
        let finding = &findings[index];
        // Subject and grouping notes list many claims for another reason; they stand alone
        // so they do not pull unrelated decisions into one group.
        if STANDALONE_KINDS.contains(&finding.kind.as_str()) {
            continue;
        }
        for key in finding.claim_ids.iter().chain(&finding.locations) {
            match owner.get(key.as_str()) {
                Some(&other) => {
                    let (left, right) = (root(&mut parent, index), root(&mut parent, other));
                    parent[left.max(right)] = left.min(right);
                }
                None => {
                    owner.insert(key.as_str(), index);
                }
            }
        }
    }
    let mut members = BTreeMap::<usize, Vec<usize>>::new();
    for &index in &review {
        members
            .entry(root(&mut parent, index))
            .or_default()
            .push(index);
    }
    let mut groups = members
        .into_values()
        .map(|indexes| {
            let lead = indexes
                .iter()
                .copied()
                .min_by_key(|index| (conflict_rank(&findings[*index].kind), *index))
                .unwrap_or(indexes[0]);
            let mut claim_ids = indexes
                .iter()
                .flat_map(|index| findings[*index].claim_ids.iter().cloned())
                .collect::<Vec<_>>();
            claim_ids.sort();
            claim_ids.dedup();
            ReviewGroup {
                lead_kind: findings[lead].kind.clone(),
                findings: indexes,
                claim_ids,
            }
        })
        .collect::<Vec<_>>();
    groups.sort_by(|left, right| {
        conflict_rank(&left.lead_kind)
            .cmp(&conflict_rank(&right.lead_kind))
            .then_with(|| right.findings.len().cmp(&left.findings.len()))
            .then_with(|| left.findings.cmp(&right.findings))
    });
    groups
}

fn active(claims: &[CanonicalClaim]) -> Vec<&CanonicalClaim> {
    claims
        .iter()
        .filter(|claim| !crate::rag::is_retired(claim))
        .collect()
}

/// Text compared for "same apart from spacing, case or punctuation": letters and digits, with
/// separators inside numbers kept, so `10.00` and `1000` or `v1.2` and `v12` stay different.
fn exact_text(fact: &str) -> String {
    let characters = fact.chars().collect::<Vec<_>>();
    let mut out = String::new();
    for (index, character) in characters.iter().enumerate() {
        let between_digits = index > 0
            && characters[index - 1].is_ascii_digit()
            && characters.get(index + 1).is_some_and(char::is_ascii_digit);
        if character.is_alphanumeric() {
            out.extend(character.to_lowercase());
        } else if matches!(character, '.' | ',' | ':' | '/') && between_digits {
            out.push(*character);
        } else if *character == '-' && characters.get(index + 1).is_some_and(char::is_ascii_digit) {
            out.push('-');
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A duplicate group is `safe` only when kind, subject and lifetime are the same too.
fn same_labels(group: &[&CanonicalClaim]) -> bool {
    group.windows(2).all(|pair| {
        pair[0].kind == pair[1].kind
            && pair[0].subject == pair[1].subject
            && pair[0].lifetime == pair[1].lifetime
    })
}

fn finding(kind: &str, grade: Grade, claims: &[&CanonicalClaim], detail: String) -> Finding {
    Finding {
        kind: kind.to_owned(),
        grade,
        claim_ids: claims.iter().map(|claim| claim.claim_id.clone()).collect(),
        claim_keys: claims.iter().map(|claim| claim.claim_key.clone()).collect(),
        locations: Vec::new(),
        detail,
    }
}

/// Newest first: the kept claim of a duplicate group is the most recent statement.
fn newest_first(mut group: Vec<&CanonicalClaim>) -> Vec<&CanonicalClaim> {
    group.sort_by(|left, right| {
        right
            .revision
            .cmp(&left.revision)
            .then_with(|| left.claim_id.cmp(&right.claim_id))
    });
    group
}

fn duplicates(claims: &[&CanonicalClaim], findings: &mut Vec<Finding>) -> BTreeSet<String> {
    let mut exact: BTreeMap<(String, String), Vec<&CanonicalClaim>> = BTreeMap::new();
    for claim in claims {
        exact
            .entry((
                claim.collection_id.clone(),
                exact_text(&claim.normalized_fact),
            ))
            .or_default()
            .push(claim);
    }
    let mut grouped = BTreeSet::new();
    for group in exact.into_values().filter(|group| group.len() > 1) {
        let group = newest_first(group);
        grouped.extend(group.iter().map(|claim| claim.claim_id.clone()));
        let (grade, detail) = if same_labels(&group) {
            (
                Grade::Safe,
                "same text apart from spacing, case or punctuation",
            )
        } else {
            (
                Grade::Review,
                "same text, but kind, subject or lifetime differ",
            )
        };
        findings.push(finding("exact-duplicate", grade, &group, detail.to_owned()));
    }
    let words = claims
        .iter()
        .map(|claim| crate::rule_gate::word_set(&claim.normalized_fact))
        .collect::<Vec<_>>();
    for (index, claim) in claims.iter().enumerate() {
        if grouped.contains(&claim.claim_id) {
            continue;
        }
        let mut group = vec![*claim];
        for (offset, other) in claims[index + 1..].iter().enumerate() {
            if other.collection_id == claim.collection_id
                && !grouped.contains(&other.claim_id)
                && crate::rule_gate::near_duplicate_words(
                    &words[index],
                    &claim.normalized_fact,
                    &words[index + 1 + offset],
                    &other.normalized_fact,
                )
            {
                group.push(other);
            }
        }
        if group.len() > 1 {
            grouped.extend(group.iter().map(|claim| claim.claim_id.clone()));
            findings.push(finding(
                "near-duplicate",
                Grade::Review,
                &newest_first(group),
                "nearly the same words with the same numbers and negation".to_owned(),
            ));
        }
    }
    grouped
}

fn contradictions(claims: &[&CanonicalClaim], findings: &mut Vec<Finding>) {
    use crate::rule_gate::{overlap, values_differ_pub, word_set, OPPOSITE_OVERLAP_PERMILLE};
    let words = claims
        .iter()
        .map(|claim| word_set(&claim.normalized_fact))
        .collect::<Vec<_>>();
    let mut candidates = Vec::new();
    for (index, claim) in claims.iter().enumerate() {
        for (offset, other) in claims[index + 1..].iter().enumerate() {
            if other.collection_id != claim.collection_id || other.claim_key == claim.claim_key {
                continue;
            }
            // The same gate rule as S18: same subject, or a real word overlap.
            let same_subject = claim.subject.is_some() && claim.subject == other.subject;
            let (permille, shared) = overlap(&words[index], &words[index + 1 + offset]);
            // Same subject needs a smaller overlap, but not none: unrelated rules of one
            // subject differ in negation all the time.
            if (permille >= OPPOSITE_OVERLAP_PERMILLE
                || (same_subject && permille >= SAME_SUBJECT_OVERLAP_PERMILLE))
                && shared >= 2
                && values_differ_pub(&claim.normalized_fact, &other.normalized_fact)
            {
                candidates.push((same_subject, permille, *claim, *other));
            }
        }
    }
    // Most likely first: same subject, then the larger overlap.
    candidates.sort_by(|left, right| right.0.cmp(&left.0).then(right.1.cmp(&left.1)));
    for (same_subject, permille, claim, other) in candidates {
        findings.push(finding(
            "contradiction-candidate",
            Grade::Review,
            &newest_first(vec![claim, other]),
            format!(
                "shared words with a different number or negation (overlap {permille}‰{})",
                if same_subject { ", same subject" } else { "" }
            ),
        ));
    }
}

/// File extensions that make a backtick token a file path.
const PATH_EXTENSIONS: &[&str] = &[
    ".rs", ".md", ".json", ".toml", ".yml", ".yaml", ".py", ".ts", ".js", ".sh", ".ps1", ".html",
    ".css", ".txt", ".jinja",
];

/// A backtick token that names a project path: no spaces or URL, not a number or unit, and
/// either a folder path with a letter in its first segment or a known file extension.
fn looks_like_path(token: &str) -> bool {
    if token.contains(' ') || token.contains("://") || token.starts_with('-') {
        return false;
    }
    let first = token.trim_start_matches("./");
    if first
        .chars()
        .next()
        .is_none_or(|character| character.is_ascii_digit())
    {
        return false;
    }
    let segment_has_letter = first
        .split('/')
        .next()
        .is_some_and(|segment| segment.chars().any(char::is_alphabetic));
    (first.contains('/') && segment_has_letter)
        || PATH_EXTENSIONS
            .iter()
            .any(|extension| first.ends_with(extension))
}

/// Backtick-quoted paths and `hive <command>` mentions in a fact.
fn references(fact: &str) -> (Vec<String>, Vec<String>) {
    let mut paths = Vec::new();
    let mut commands = Vec::new();
    for (index, quoted) in fact.split('`').enumerate() {
        if index % 2 == 0 || quoted.is_empty() {
            continue;
        }
        if let Some(rest) = quoted.strip_prefix("hive ") {
            if let Some(command) = rest.split_whitespace().next() {
                commands.push(command.to_owned());
            }
        } else if looks_like_path(quoted) {
            paths.push(quoted.trim_start_matches("./").to_owned());
        }
    }
    (paths, commands)
}

fn dead_references(
    claims: &[&CanonicalClaim],
    context: &PlanContext,
    findings: &mut Vec<Finding>,
) -> usize {
    let mut unverifiable = 0_usize;
    for claim in claims {
        let (paths, commands) = references(&claim.normalized_fact);
        for command in commands {
            if !context.hive_commands.is_empty() && !context.hive_commands.contains(&command) {
                findings.push(finding(
                    "dead-reference",
                    Grade::Review,
                    &[*claim],
                    format!("`hive {command}` is not a current command"),
                ));
            }
        }
        // A path is checked only for claims of the target's collection, directly on disk;
        // anything else is counted as unverifiable instead of being called dead.
        let checkable = context
            .target
            .as_ref()
            .filter(|_| context.target_collection.as_deref() == Some(claim.collection_id.as_str()));
        for path in paths {
            let relative = path.trim_end_matches('/');
            match checkable {
                Some(target)
                    if !relative.starts_with('~')
                        && !relative.starts_with('/')
                        && !relative.contains(':')
                        && !relative.contains("..") =>
                {
                    if !target.join(relative).exists() {
                        findings.push(finding(
                            "dead-reference",
                            Grade::Review,
                            &[*claim],
                            format!("`{relative}` does not exist in the target folder"),
                        ));
                    }
                }
                _ => unverifiable += 1,
            }
        }
    }
    unverifiable
}

fn ended(claims: &[&CanonicalClaim], context: &PlanContext, findings: &mut Vec<Finding>) {
    for claim in claims {
        let lifetime = claim.lifetime.as_ref();
        if let Some(end) = lifetime.and_then(|lifetime| lifetime.expires_at.as_deref()) {
            if end < context.cutoff.as_str() {
                findings.push(finding(
                    "ended-temporary",
                    Grade::Safe,
                    &[*claim],
                    format!("temporary instruction ended on {end}"),
                ));
                continue;
            }
        }
        if let Some(review) = lifetime.and_then(|lifetime| lifetime.review_after.as_deref()) {
            if review < context.cutoff.as_str() {
                findings.push(finding(
                    "review-due",
                    Grade::Review,
                    &[*claim],
                    format!("confirm again: review date {review} has passed"),
                ));
            }
        }
        let lower = claim.normalized_fact.to_lowercase();
        if lifetime
            .and_then(|lifetime| lifetime.expires_at.as_ref())
            .is_none()
            && ONE_TIME_WORDS.iter().any(|word| lower.contains(word))
        {
            findings.push(finding(
                "possibly-temporary",
                Grade::Review,
                &[*claim],
                "one-time wording without an end date".to_owned(),
            ));
        }
        if TOMBSTONE_WORDS.iter().any(|word| lower.contains(word)) {
            findings.push(finding(
                "tombstone",
                Grade::Review,
                &[*claim],
                "records only that something was deleted or stopped".to_owned(),
            ));
        }
        if let Some(documents) = &context.documents_text {
            let fact = exact_text(&claim.normalized_fact);
            if fact.chars().count() >= 24 && documents.contains(&fact) {
                findings.push(finding(
                    "readable-from-project",
                    Grade::Review,
                    &[*claim],
                    "the target's documents already say this".to_owned(),
                ));
            }
        }
    }
}

fn pinned(claim: &CanonicalClaim) -> bool {
    claim
        .lifetime
        .as_ref()
        .is_some_and(|lifetime| lifetime.pinned)
}

/// S11: claims nobody retrieved for a long time become reconfirmation candidates, never
/// automatic deprecations. Without a usage log, or before it is old enough, nothing is reported.
fn unused(claims: &[&CanonicalClaim], context: &PlanContext, findings: &mut Vec<Finding>) {
    let (Some(before), Some(started)) = (&context.unused_before, &context.usage_started) else {
        return;
    };
    for claim in claims.iter().filter(|claim| !pinned(claim)) {
        let lifetime = claim.lifetime.as_ref();
        // Recorded or reconfirmed since the cutoff: too new to call unused. Ended temporary
        // instructions are deleted by the safe step anyway.
        let recent = lifetime
            .into_iter()
            .flat_map(|lifetime| [&lifetime.recorded_at, &lifetime.reconfirmed_at])
            .flatten()
            .any(|day| day.get(..10).unwrap_or(day) >= before.as_str());
        let ended = lifetime
            .and_then(|lifetime| lifetime.expires_at.as_deref())
            .is_some_and(|end| end < context.cutoff.as_str());
        if recent || ended {
            continue;
        }
        let detail = match context.last_used.get(&claim.claim_id) {
            Some(last) if last < before => {
                format!("not retrieved since {last}; confirm it is still useful")
            }
            None if started <= before => {
                format!(
                    "not retrieved since counting started on {started}; confirm it is still useful"
                )
            }
            _ => continue,
        };
        findings.push(finding("unused", Grade::Review, &[*claim], detail));
    }
}

fn structure(claims: &[&CanonicalClaim], all: &[CanonicalClaim], findings: &mut Vec<Finding>) {
    let mut subjects: BTreeMap<&str, Vec<&CanonicalClaim>> = BTreeMap::new();
    for claim in claims {
        if let Some(subject) = claim.subject.as_deref() {
            subjects.entry(subject).or_default().push(claim);
        }
    }
    let compact = |subject: &str| -> String {
        subject
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect()
    };
    let names = subjects.keys().copied().collect::<Vec<_>>();
    for (index, name) in names.iter().enumerate() {
        for other in &names[index + 1..] {
            if compact(name) == compact(other) {
                findings.push(Finding {
                    kind: "subject-spelling".to_owned(),
                    grade: Grade::Review,
                    claim_ids: Vec::new(),
                    claim_keys: Vec::new(),
                    locations: Vec::new(),
                    detail: format!("`{name}` and `{other}` look like one subject"),
                });
            }
        }
    }
    let unsubjected = claims
        .iter()
        .filter(|claim| claim.subject.is_none())
        .count();
    if unsubjected > 0 {
        // S11: subjects are proposed and applied in one reviewed step by the subjects command.
        findings.push(Finding {
            kind: "unsubjected".to_owned(),
            grade: Grade::Review,
            claim_ids: Vec::new(),
            claim_keys: Vec::new(),
            locations: Vec::new(),
            detail: format!(
                "{unsubjected} claims have no subject; propose subjects with `hive knowledge subjects preview`"
            ),
        });
    }
    for (name, members) in &subjects {
        if members.len() > OVERSIZED_SUBJECT {
            findings.push(Finding {
                kind: "oversized-subject".to_owned(),
                grade: Grade::Review,
                claim_ids: Vec::new(),
                claim_keys: Vec::new(),
                locations: Vec::new(),
                detail: format!(
                    "`{name}` holds {} claims; consider subtopics",
                    members.len()
                ),
            });
        }
    }
    let ids = all
        .iter()
        .map(|claim| claim.claim_id.as_str())
        .collect::<BTreeSet<_>>();
    for claim in all
        .iter()
        .filter(|claim| claim.status == AssertionStatus::Superseded)
    {
        if claim
            .replacement
            .as_deref()
            .is_none_or(|replacement| !ids.contains(replacement))
        {
            findings.push(finding(
                "broken-supersede-chain",
                Grade::Review,
                &[claim],
                "superseded claim without an existing replacement".to_owned(),
            ));
        }
    }
}

/// Wording that makes a project-only fact read as user-wide (rehome to global).
const USER_WIDE_WORDS: &[&str] = &[
    "all projects",
    "every project",
    "any project",
    "across projects",
    "all repositories",
    "every repository",
    "모든 프로젝트",
    "모든 저장소",
    "프로젝트마다",
    "어느 프로젝트",
    "프로젝트 공통",
];

/// Finding kinds about where a fact lives; [`annotate_projects`] leaves them as they are.
const PROJECT_KINDS: &[&str] = &[
    "rehome",
    "project-folder-missing",
    "orphan-project-facts",
    "project-card-source-missing",
];

/// The rehome question: where the fact belongs, with the suggested place first.
fn rehome_detail(why: &str, suggested: &str, current: &str) -> String {
    format!(
        "{why}; ask where it belongs with the 3 save choices: {suggested} (suggested), both, or keep {current}"
    )
}

/// Project rot links: facts of collections that left the catalog, facts of projects whose
/// folder is gone, and deleted files a project card still lists (PR-C).
fn rot_findings(
    orphans: &BTreeMap<&str, Vec<&CanonicalClaim>>,
    homeless: &BTreeMap<&str, Vec<&CanonicalClaim>>,
    projects: &[CatalogProject],
    findings: &mut Vec<Finding>,
) {
    for (collection, members) in orphans {
        findings.push(finding(
            "orphan-project-facts",
            Grade::Review,
            members,
            format!(
                "{} facts belong to collection `{collection}`, which is no longer in the project catalog; rehome each (global or a catalog project) or deprecate it",
                members.len()
            ),
        ));
    }
    for (name, members) in homeless {
        findings.push(finding(
            "project-folder-missing",
            Grade::Review,
            members,
            format!(
                "project `{name}` has no folder at any recorded path; its {} facts stay retrievable with `--project {name}`; register the moved folder with `hive project register`, or rehome or deprecate the facts",
                members.len()
            ),
        ));
    }
    for project in projects
        .iter()
        .filter(|project| !project.folder_missing && !project.missing_sources.is_empty())
    {
        findings.push(Finding {
            kind: "project-card-source-missing".to_owned(),
            grade: Grade::Review,
            claim_ids: Vec::new(),
            claim_keys: Vec::new(),
            locations: Vec::new(),
            detail: format!(
                "project `{}` card lists deleted files ({}); facts about them may be stale; `hive project list` rebuilds the card",
                project.name,
                project.missing_sources.join(", ")
            ),
        });
    }
}

/// Rehome proposals and project rot links (cross-project PR-C). Returns why findings that
/// need the catalog were skipped. Facts are only proposed for a move; nothing is moved here.
fn project_links(
    claims: &[&CanonicalClaim],
    catalog: &CatalogView,
    findings: &mut Vec<Finding>,
) -> Option<String> {
    let (projects, others, skipped) = match catalog {
        CatalogView::NotChecked => return None,
        CatalogView::Unavailable(reason) => (&[][..], None, Some(reason.clone())),
        CatalogView::Known {
            projects,
            other_collections,
        } => (
            projects.as_slice(),
            Some(other_collections),
            projects.is_empty().then(|| {
                "the project catalog has no projects yet; register one with `hive project register --target <folder>`".to_owned()
            }),
        ),
    };
    let by_id = projects
        .iter()
        .map(|project| (project.collection_id.as_str(), project))
        .collect::<BTreeMap<_, _>>();
    let global = crate::collection::USER_ROOT_COLLECTION_ID;
    let mut orphans: BTreeMap<&str, Vec<&CanonicalClaim>> = BTreeMap::new();
    let mut homeless: BTreeMap<&str, Vec<&CanonicalClaim>> = BTreeMap::new();
    for claim in claims {
        let named = mentioned_projects(&claim.normalized_fact, projects);
        let owner = by_id.get(claim.collection_id.as_str()).copied();
        if claim.collection_id == global {
            if let [(_, only)] = named.as_slice() {
                let detail = rehome_detail(
                    &format!("global fact names only catalog project `{only}`"),
                    &format!("project `{only}`"),
                    "global",
                );
                findings.push(finding("rehome", Grade::Review, &[*claim], detail));
            }
            continue;
        }
        let current = owner.map_or_else(
            || format!("collection `{}`", claim.collection_id),
            |project| format!("project `{}`", project.name),
        );
        match (owner, others) {
            (None, Some(others)) if !others.contains(&claim.collection_id) => {
                orphans.entry(&claim.collection_id).or_default().push(claim);
            }
            (Some(project), _) if project.folder_missing => {
                homeless.entry(&project.name).or_default().push(claim);
            }
            _ => {}
        }
        let lower = claim.normalized_fact.to_lowercase();
        let wide = USER_WIDE_WORDS.iter().find(|word| lower.contains(**word));
        if let (Some(word), true) = (wide, claim.visibility != RagVisibility::Shared) {
            let detail = rehome_detail(
                &format!("project-only fact reads as user-wide (`{word}`)"),
                "global",
                &current,
            );
            findings.push(finding("rehome", Grade::Review, &[*claim], detail));
        } else if let ([(other, only)], Some(project)) = (named.as_slice(), owner) {
            if other.collection_id != project.collection_id {
                let detail = rehome_detail(
                    &format!(
                        "fact of project `{}` names only project `{only}`",
                        project.name
                    ),
                    &format!("project `{only}`"),
                    &current,
                );
                findings.push(finding("rehome", Grade::Review, &[*claim], detail));
            }
        }
    }
    rot_findings(&orphans, &homeless, projects, findings);
    skipped
}

/// Point findings at the catalog project their facts belong to: a finding whose claims all
/// live in one catalog project gets ` [project <name>]` at the end of its detail (PR-C).
pub fn annotate_projects(
    findings: &mut [Finding],
    claims: &[CanonicalClaim],
    catalog: &CatalogView,
) {
    let CatalogView::Known { projects, .. } = catalog else {
        return;
    };
    let names = projects
        .iter()
        .map(|project| (project.collection_id.as_str(), project.name.as_str()))
        .collect::<BTreeMap<_, _>>();
    let collection = claims
        .iter()
        .map(|claim| (claim.claim_id.as_str(), claim.collection_id.as_str()))
        .collect::<BTreeMap<_, _>>();
    for finding in findings
        .iter_mut()
        .filter(|finding| !PROJECT_KINDS.contains(&finding.kind.as_str()))
    {
        let mut owners = finding
            .claim_ids
            .iter()
            .filter_map(|id| collection.get(id.as_str()).copied())
            .collect::<BTreeSet<_>>()
            .into_iter();
        if let (Some(owner), None) = (owners.next(), owners.next()) {
            if let Some(name) = names.get(owner) {
                let _ = write!(finding.detail, " [project `{name}`]");
            }
        }
    }
}

/// Build the read-only optimization plan for `claims`.
#[must_use]
pub fn optimize_plan(claims: &[CanonicalClaim], context: &PlanContext) -> OptimizePlan {
    let live = active(claims);
    let mut findings = Vec::new();
    duplicates(&live, &mut findings);
    contradictions(&live, &mut findings);
    let unverifiable_references = dead_references(&live, context, &mut findings);
    ended(&live, context, &mut findings);
    unused(&live, context, &mut findings);
    structure(&live, claims, &mut findings);
    annotate_projects(&mut findings, claims, &context.catalog);
    let project_checks_skipped = project_links(&live, &context.catalog, &mut findings);
    // Stable sort: within a kind the producers' order (most likely first) is kept.
    findings.sort_by(|left, right| {
        left.grade
            .cmp(&right.grade)
            .then_with(|| left.kind.cmp(&right.kind))
    });
    let mut counts = BTreeMap::new();
    for finding in &findings {
        *counts.entry(finding.kind.clone()).or_insert(0) += 1;
    }
    OptimizePlan {
        as_of: context.as_of.clone(),
        unverifiable_references,
        documents_truncated: context.documents_truncated,
        volume: Volume {
            active_claims: live.len(),
            active_fact_bytes: live.iter().map(|claim| claim.normalized_fact.len()).sum(),
            superseded_claims: claims
                .iter()
                .filter(|claim| claim.status == AssertionStatus::Superseded)
                .count(),
            deprecated_claims: claims.len()
                - live.len()
                - claims
                    .iter()
                    .filter(|claim| claim.status == AssertionStatus::Superseded)
                    .count(),
            unsubjected_claims: live.iter().filter(|claim| claim.subject.is_none()).count(),
        },
        groups: review_groups(&findings),
        findings,
        counts,
        project_checks_skipped,
    }
}

/// Normalized document text used by the "can be read again" check.
#[must_use]
pub fn normalize_documents(text: &str) -> String {
    exact_text(text)
}

#[cfg(test)]
mod tests {
    use super::{looks_like_path, optimize_plan, Grade, PlanContext};
    use crate::rag::{CanonicalClaim, ClaimLifetime};
    use std::collections::BTreeSet;

    fn claim(
        id: &str,
        key: &str,
        fact: &str,
        subject: Option<&str>,
        revision: u64,
    ) -> CanonicalClaim {
        serde_json::from_value(serde_json::json!({
            "claim_id": format!("claim-{id}"), "claim_key": key, "collection_id": "user-root",
            "locator": format!(".hive/knowledge/Claims/user-root/claim-{id}.md"),
            "kind": "convention", "status": "user-stated", "visibility": "shared",
            "normalized_fact": fact, "subject": subject,
            "provenance": {"source_kind": "user-statement", "summary": "s", "locator": "l",
                "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"},
            "revision": revision, "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        }))
        .expect("claim")
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn plan_reports_each_finding_kind_with_its_grade() {
        let mut ended = claim("e", "freeze", "Deploy freeze for payments", None, 1);
        ended.lifetime = Some(ClaimLifetime {
            expires_at: Some("2026-01-01".to_owned()),
            ..ClaimLifetime::default()
        });
        let claims = vec![
            claim("a", "font-a", "Use Pretendard for Korean text.", None, 1),
            claim("b", "font-b", "use pretendard for korean text", None, 3),
            claim(
                "c",
                "tabs",
                "Use 2 spaces for indentation in Python",
                Some("code/style"),
                1,
            ),
            claim(
                "d",
                "tabs-4",
                "Use 4 spaces for indentation in Python",
                Some("code/style"),
                2,
            ),
            claim(
                "f",
                "old-script",
                "Run `scripts/missing.py` before `hive nonexistent` checks",
                None,
                1,
            ),
            claim("g", "gone", "The old dashboard was deleted", None, 1),
            claim("h", "units", "Wait `0.2초` at `200cm/s`", None, 1),
            ended,
        ];
        let target = std::env::temp_dir().join("hive-optimize-plan-test");
        std::fs::create_dir_all(target.join("scripts")).expect("target");
        let context = PlanContext {
            as_of: "2026-12-04".to_owned(),
            cutoff: "2026-12-03".to_owned(),
            target: Some(target),
            target_collection: Some("user-root".to_owned()),
            documents_truncated: false,
            hive_commands: BTreeSet::from(["knowledge".to_owned()]),
            documents_text: None,
            ..PlanContext::default()
        };
        let plan = optimize_plan(&claims, &context);
        let kinds = plan
            .findings
            .iter()
            .map(|f| (f.kind.as_str(), f.grade))
            .collect::<Vec<_>>();
        assert!(kinds.contains(&("exact-duplicate", Grade::Safe)));
        assert!(kinds.contains(&("ended-temporary", Grade::Safe)));
        assert!(kinds.contains(&("contradiction-candidate", Grade::Review)));
        assert!(kinds.contains(&("tombstone", Grade::Review)));
        assert_eq!(
            plan.counts["dead-reference"], 2,
            "missing script and command, not units"
        );
        let duplicate = plan
            .findings
            .iter()
            .find(|f| f.kind == "exact-duplicate")
            .expect("dup");
        assert_eq!(
            duplicate.claim_keys[0], "font-b",
            "the newest statement is kept"
        );
        assert_eq!(plan.findings[0].grade, Grade::Safe, "safe findings first");
        assert_eq!(optimize_plan(&claims, &context), plan, "deterministic");
        assert_eq!(optimize_plan(&[], &context).findings.len(), 0);
        // Numbers are not squashed, and different labels make an exact duplicate a review item.
        let money = vec![
            claim("m1", "fee-a", "The fee is 10.00 per seat", None, 1),
            claim("m2", "fee-b", "The fee is 1000 per seat", None, 2),
            claim("v1", "ver-a", "Pin version v1.2 for the CLI", None, 1),
            claim("v2", "ver-b", "Pin version v12 for the CLI", None, 2),
        ];
        assert_eq!(
            optimize_plan(&money, &context)
                .counts
                .get("exact-duplicate"),
            None
        );
        let mut labeled = claim(
            "l2",
            "font-c",
            "Use Pretendard for Korean text.",
            Some("design/font"),
            4,
        );
        labeled.lifetime = Some(ClaimLifetime {
            pinned: true,
            ..ClaimLifetime::default()
        });
        let mixed = vec![claims[0].clone(), labeled];
        let review = optimize_plan(&mixed, &context);
        let dup = review
            .findings
            .iter()
            .find(|f| f.kind == "exact-duplicate")
            .expect("dup");
        assert_eq!(dup.grade, Grade::Review);
        // Another collection's paths are unverifiable, never dead.
        let elsewhere = PlanContext {
            target_collection: Some("other".to_owned()),
            ..context.clone()
        };
        let plan = optimize_plan(&claims, &elsewhere);
        assert_eq!(
            plan.counts.get("dead-reference").copied().unwrap_or(0),
            1,
            "only the command"
        );
        assert_eq!(plan.unverifiable_references, 1);
    }

    #[test]
    fn review_findings_are_grouped_by_shared_claims_most_likely_conflict_first() {
        use super::{review_groups, Finding};
        let make = |kind: &str, grade: Grade, ids: &[&str]| Finding {
            kind: kind.to_owned(),
            grade,
            claim_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
            claim_keys: ids.iter().map(|id| (*id).to_owned()).collect(),
            locations: Vec::new(),
            detail: String::new(),
        };
        let findings = vec![
            make("exact-duplicate", Grade::Safe, &["a", "z"]),
            make("dead-reference", Grade::Review, &["d"]),
            make("near-duplicate", Grade::Review, &["a", "b"]),
            make("review-due", Grade::Review, &["b"]),
            make("contradiction-candidate", Grade::Review, &["b", "c"]),
            make("unsubjected", Grade::Review, &["a", "c", "d"]),
        ];
        let groups = review_groups(&findings);
        // Safe findings are not asked; the unsubjected note links nothing.
        assert_eq!(groups.len(), 3, "{groups:?}");
        assert_eq!(groups[0].lead_kind, "contradiction-candidate");
        assert_eq!(groups[0].findings, vec![2, 3, 4]);
        assert_eq!(groups[0].claim_ids, vec!["a", "b", "c"]);
        assert_eq!(groups[1].lead_kind, "dead-reference");
        assert_eq!(groups[2].lead_kind, "unsubjected");
    }

    #[test]
    fn unused_claims_need_an_old_enough_usage_log_and_pinned_rules_stay_out() {
        let mut pinned = claim("p", "pin", "Always answer in Korean", Some("lang/reply"), 1);
        pinned.lifetime = Some(ClaimLifetime {
            pinned: true,
            ..ClaimLifetime::default()
        });
        // Recorded after the cutoff: too new to call unused, even never retrieved.
        let mut fresh = claim(
            "f",
            "fresh",
            "Name branches feature/x",
            Some("git/branch"),
            1,
        );
        fresh.lifetime = Some(ClaimLifetime {
            recorded_at: Some("2026-12-01T09:00:00Z".to_owned()),
            ..ClaimLifetime::default()
        });
        // Ended temporary instructions are deleted by the safe step, never asked about.
        let mut ended = claim("e", "ended", "Skip the lint today", Some("ci/lint"), 1);
        ended.lifetime = Some(ClaimLifetime {
            expires_at: Some("2026-11-01".to_owned()),
            ..ClaimLifetime::default()
        });
        let claims = vec![
            claim("u", "used", "Use pnpm for installs", Some("tools/node"), 1),
            claim("o", "old", "Use yarn for workspaces", Some("tools/node"), 1),
            claim(
                "n",
                "never",
                "Prefer tabs in Makefiles",
                Some("tools/make"),
                1,
            ),
            claim("s", "nosubject", "Keep commits small", None, 1),
            pinned,
            fresh,
            ended,
        ];
        let base = PlanContext {
            as_of: "2026-12-07".to_owned(),
            cutoff: "2026-12-06".to_owned(),
            ..PlanContext::default()
        };
        let plan = optimize_plan(&claims, &base);
        assert_eq!(
            plan.counts.get("unused"),
            None,
            "no usage log, no candidates"
        );
        assert_eq!(plan.counts["unsubjected"], 1);
        let recent = PlanContext {
            usage_started: Some("2026-11-01".to_owned()),
            unused_before: Some("2026-09-08".to_owned()),
            ..base.clone()
        };
        assert_eq!(
            optimize_plan(&claims, &recent).counts.get("unused"),
            None,
            "counting started too recently to call anything unused"
        );
        let old = PlanContext {
            usage_started: Some("2026-06-01".to_owned()),
            unused_before: Some("2026-09-08".to_owned()),
            last_used: [
                ("claim-u".to_owned(), "2026-12-01".to_owned()),
                ("claim-o".to_owned(), "2026-07-01".to_owned()),
            ]
            .into_iter()
            .collect(),
            ..base
        };
        let plan = optimize_plan(&claims, &old);
        let mut unused = plan
            .findings
            .iter()
            .filter(|finding| finding.kind == "unused")
            .map(|finding| {
                assert_eq!(
                    finding.grade,
                    Grade::Review,
                    "never deprecated automatically"
                );
                finding.claim_keys[0].as_str()
            })
            .collect::<Vec<_>>();
        unused.sort_unstable();
        assert_eq!(
            unused,
            ["never", "nosubject", "old"],
            "pinned and recently used stay out"
        );
    }

    fn project(id: &str, name: &str, missing: bool, sources: &[&str]) -> super::CatalogProject {
        super::CatalogProject {
            collection_id: id.to_owned(),
            name: name.to_owned(),
            names: vec![name.to_owned()],
            folder_missing: missing,
            missing_sources: sources.iter().map(|path| (*path).to_owned()).collect(),
        }
    }

    fn placed(id: &str, fact: &str, collection: &str, visibility: &str) -> CanonicalClaim {
        let mut claim = claim(id, id, fact, Some("misc/notes"), 1);
        collection.clone_into(&mut claim.collection_id);
        claim.visibility =
            serde_json::from_value(serde_json::json!(visibility)).expect("visibility");
        claim
    }

    fn catalog() -> super::CatalogView {
        super::CatalogView::Known {
            projects: vec![
                project("p-ori", "오리레키", false, &["DESIGN.md"]),
                project("p-shop", "shopfront", false, &[]),
                project("p-gone", "oldsite", true, &[]),
            ],
            other_collections: BTreeSet::from(["user-root".to_owned()]),
        }
    }

    /// Cross-project PR-C: rehome proposals, orphaned and homeless project facts, deleted card
    /// evidence, and stale findings pointed at their project.
    #[test]
    fn project_links_propose_rehomes_and_report_project_rot() {
        let claims = vec![
            placed("g1", "오리레키의 카드 색은 남색", "user-root", "shared"),
            placed(
                "g2",
                "shopfront and 오리레키 share a font",
                "user-root",
                "shared",
            ),
            placed(
                "w1",
                "Use pnpm in all projects",
                "p-shop",
                "project-private",
            ),
            placed(
                "x1",
                "checkout uses 오리레키 tokens",
                "p-shop",
                "project-private",
            ),
            placed("o1", "An orphaned fact", "p-removed", "project-private"),
            placed("m1", "Old site deploys by FTP", "p-gone", "project-private"),
            placed(
                "d1",
                "Run `scripts/gone.py` daily",
                "p-shop",
                "project-private",
            ),
        ];
        let context = PlanContext {
            as_of: "2026-12-09".to_owned(),
            cutoff: "2026-12-08".to_owned(),
            hive_commands: BTreeSet::from(["knowledge".to_owned()]),
            catalog: catalog(),
            ..PlanContext::default()
        };
        let plan = optimize_plan(&claims, &context);
        let keys = |kind: &str| {
            plan.findings
                .iter()
                .filter(|finding| finding.kind == kind)
                .flat_map(|finding| finding.claim_keys.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(keys("rehome"), ["g1", "w1", "x1"], "{:#?}", plan.findings);
        let global = plan
            .findings
            .iter()
            .find(|f| f.claim_keys == ["g1"])
            .expect("g1");
        assert!(global
            .detail
            .contains("project `오리레키` (suggested), both, or keep global"));
        assert_eq!(keys("orphan-project-facts"), ["o1"]);
        assert_eq!(keys("project-folder-missing"), ["m1"]);
        assert_eq!(plan.counts["project-card-source-missing"], 1);
        assert_eq!(plan.project_checks_skipped, None);
        assert!(plan
            .findings
            .iter()
            .all(|finding| finding.grade == Grade::Review));
        // Without a catalog only the user-wide wording is proposed, and the reason is reported.
        let unavailable = PlanContext {
            catalog: super::CatalogView::Unavailable("no catalog here".to_owned()),
            ..context.clone()
        };
        let plan = optimize_plan(&claims, &unavailable);
        let rehomed = plan
            .findings
            .iter()
            .filter(|finding| finding.kind == "rehome")
            .flat_map(|finding| finding.claim_keys.clone())
            .collect::<Vec<_>>();
        assert_eq!(rehomed, ["w1"]);
        assert_eq!(
            plan.project_checks_skipped.as_deref(),
            Some("no catalog here")
        );
        assert_eq!(plan.counts.get("orphan-project-facts"), None);
        // Not checked at all: no project findings and no skip note.
        let unchecked = optimize_plan(
            &claims,
            &PlanContext {
                catalog: super::CatalogView::NotChecked,
                ..context
            },
        );
        assert_eq!(unchecked.counts.get("rehome"), None);
        assert_eq!(unchecked.project_checks_skipped, None);
    }

    #[test]
    fn stale_findings_point_at_their_project() {
        let claims = vec![placed(
            "d1",
            "Run `hive gone` daily",
            "p-shop",
            "project-private",
        )];
        let context = PlanContext {
            hive_commands: BTreeSet::from(["knowledge".to_owned()]),
            catalog: catalog(),
            ..PlanContext::default()
        };
        let plan = optimize_plan(&claims, &context);
        let dead = plan
            .findings
            .iter()
            .find(|f| f.kind == "dead-reference")
            .expect("dead");
        assert!(
            dead.detail.ends_with(" [project `shopfront`]"),
            "{}",
            dead.detail
        );
    }

    #[test]
    fn mentioned_projects_need_a_unique_long_enough_name() {
        let mut twin = project("p-twin2", "shopfront", false, &[]);
        twin.names.push("twin".to_owned());
        let projects = vec![
            project("p-shop", "shopfront", false, &[]),
            twin,
            project("p-ui", "ui", false, &[]),
        ];
        assert_eq!(
            super::mentioned_projects("the shopfront cart", &projects).len(),
            0,
            "shared name"
        );
        let found = super::mentioned_projects("TWIN design and ui", &projects);
        assert_eq!(
            found
                .iter()
                .map(|(p, name)| (p.collection_id.as_str(), *name))
                .collect::<Vec<_>>(),
            [("p-twin2", "twin")]
        );
        let korean = vec![project("p-ori", "오리레키", false, &[])];
        assert_eq!(
            super::mentioned_projects("오리레키는 어때", &korean).len(),
            1
        );
        assert_eq!(super::mentioned_projects("새오리레키", &korean).len(), 0);
    }

    #[test]
    fn path_detection_skips_numbers_units_and_urls() {
        for path in ["scripts/a.py", "docs/x", "README.md", "./crates/hive/"] {
            assert!(looks_like_path(path), "{path}");
        }
        for value in [
            "0.2초",
            "200cm/s",
            "https://x.y/z",
            "a b/c",
            "--flag",
            "1.2.3",
        ] {
            assert!(!looks_like_path(value), "{value}");
        }
    }
}
