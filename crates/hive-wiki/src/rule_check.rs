//! Rule checker over instruction files, Hive rule claims and, optionally, host memory
//! (OV170-076 S15). It extends the S8 plan with rule findings: groups of rules on one subject,
//! conflict candidates (an always-read line against a reference line is marked), stale scopes,
//! withdrawal chains. Nothing is changed. Files Hive does not own get `review` findings with a
//! suggested edit location only; host memory findings carry file name and line, never text.

use crate::optimize::{Finding, Grade};
use crate::rag::{AssertionStatus, CanonicalClaim};
use crate::rule_gate::OPPOSITE_OVERLAP_PERMILLE;
use crate::rule_gate::{
    is_rule_record, overlap_permille, shared_meaningful_words, values_differ_pub,
};
use std::collections::BTreeMap;

/// Where one rule line came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleOrigin {
    /// An always-read instruction file (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`).
    AlwaysRead,
    /// A referenced instruction file (directives, references, Skills).
    Reference,
    /// A host memory file, read only on explicit request; its text is never reported.
    HostMemory,
}

/// One rule-bearing line of an instruction or memory file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleLine {
    /// Relative path or file name.
    pub path: String,
    /// One-based line number.
    pub line: usize,
    /// Line text.
    pub text: String,
    /// Origin class.
    pub origin: RuleOrigin,
}

const WITHDRAWAL_WORDS: &[&str] = &[
    "withdrawn",
    "revoked",
    "rescinded",
    "철회",
    "취소함",
    "폐지",
];
const SCOPE_UPPER: &[&str] = &[" ONLY", "ONLY:"];
const SCOPE_WORDS: &[&str] = &["this time only", "just this once", "이번만", "이번 한 번"];
const RULE_LINE_WORDS: &[&str] = &[
    "always",
    "never",
    "must",
    "do not",
    "don't",
    "only",
    "require",
    "approval",
    "ask",
    "항상",
    "절대",
    "금지",
    "반드시",
    "필수",
    "승인",
    "묻지",
];

/// Lines of `text` that state a rule (a rule word is present).
#[must_use]
pub fn rule_lines(path: &str, text: &str, origin: &RuleOrigin) -> Vec<RuleLine> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| {
            let lower = line.to_lowercase();
            line.trim().len() > 12 && RULE_LINE_WORDS.iter().any(|word| lower.contains(word))
        })
        .map(|(index, line)| RuleLine {
            path: path.to_owned(),
            line: index + 1,
            text: line.trim().to_owned(),
            origin: origin.clone(),
        })
        .collect()
}

fn location(line: &RuleLine) -> String {
    format!("{}:{}", line.path, line.line)
}

fn versions(text: &str) -> Vec<(u64, u64, u64)> {
    let mut found = Vec::new();
    for token in text.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let parts = token.split('.').collect::<Vec<_>>();
        if parts.len() == 3 {
            if let (Ok(a), Ok(b), Ok(c)) = (parts[0].parse(), parts[1].parse(), parts[2].parse()) {
                found.push((a, b, c));
            }
        }
    }
    found
}

fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    versions(version.split('-').next().unwrap_or(version))
        .into_iter()
        .next()
}

fn scope_detail(text: &str, current: Option<(u64, u64, u64)>) -> Option<String> {
    let found = versions(text);
    if let Some(current) = current {
        if !found.is_empty() && found.iter().all(|version| *version < current) {
            return Some("names only versions older than the active one".to_owned());
        }
    }
    let lower = text.to_lowercase();
    // Uppercase scope markers such as `OVERHAUL ONLY` are matched case-sensitively, so the
    // ordinary word "only" is not a stale scope.
    SCOPE_UPPER
        .iter()
        .find(|word| text.contains(**word))
        .or_else(|| SCOPE_WORDS.iter().find(|word| lower.contains(**word)))
        .map(|word| {
            format!(
                "limited scope wording `{}`",
                word.trim().trim_end_matches(':')
            )
        })
}

fn finding(
    kind: &str,
    grade: Grade,
    claims: &[&CanonicalClaim],
    locations: Vec<String>,
    detail: String,
) -> Finding {
    Finding {
        kind: kind.to_owned(),
        grade,
        claim_ids: claims.iter().map(|claim| claim.claim_id.clone()).collect(),
        claim_keys: claims.iter().map(|claim| claim.claim_key.clone()).collect(),
        locations,
        detail,
    }
}

/// Rule findings over Hive rule claims and instruction or memory lines.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn rule_findings(
    claims: &[CanonicalClaim],
    lines: &[RuleLine],
    current_version: &str,
) -> Vec<Finding> {
    let current = parse_version(current_version);
    let rules = claims
        .iter()
        .filter(|claim| claim.status != AssertionStatus::Superseded)
        .filter(|claim| is_rule_record(claim.kind, &claim.normalized_fact))
        .collect::<Vec<_>>();
    let mut findings = Vec::new();

    // First signal: every rule claim of one subject is reported as one group (S15 case: a
    // Korean and an English rule with almost no shared words still land together).
    let mut groups: BTreeMap<(&str, &str), Vec<&CanonicalClaim>> = BTreeMap::new();
    for claim in &rules {
        if let Some(subject) = claim.subject.as_deref() {
            groups
                .entry((claim.collection_id.as_str(), subject))
                .or_default()
                .push(claim);
        }
    }
    for ((_, subject), members) in &groups {
        if members.len() > 1 {
            findings.push(finding(
                "rule-group",
                Grade::Review,
                members,
                Vec::new(),
                format!(
                    "{} rules on subject `{subject}`: read them together",
                    members.len()
                ),
            ));
        }
    }

    // Instruction line against instruction line, and against Hive rule claims.
    for (index, line) in lines.iter().enumerate() {
        for other in &lines[index + 1..] {
            if line.path == other.path {
                continue;
            }
            let related = overlap_permille(&line.text, &other.text) >= OPPOSITE_OVERLAP_PERMILLE;
            if related
                && shared_meaningful_words(&line.text, &other.text) >= 2
                && values_differ_pub(&line.text, &other.text)
            {
                let tier = matches!(
                    (&line.origin, &other.origin),
                    (RuleOrigin::AlwaysRead, RuleOrigin::Reference)
                        | (RuleOrigin::Reference, RuleOrigin::AlwaysRead)
                );
                findings.push(finding(
                    if tier { "rule-conflict-always-read" } else { "rule-conflict" },
                    Grade::Review,
                    &[],
                    vec![location(line), location(other)],
                    "shared words with a different number or negation; edit the file that does not own the rule".to_owned(),
                ));
            }
        }
        for claim in &rules {
            if overlap_permille(&line.text, &claim.normalized_fact) >= OPPOSITE_OVERLAP_PERMILLE
                && shared_meaningful_words(&line.text, &claim.normalized_fact) >= 2
                && values_differ_pub(&line.text, &claim.normalized_fact)
            {
                findings.push(finding(
                    "rule-conflict-knowledge",
                    Grade::Review,
                    &[claim],
                    vec![location(line)],
                    "an instruction line and a stored rule disagree; decide which one wins"
                        .to_owned(),
                ));
            }
        }
        if line.origin != RuleOrigin::HostMemory {
            if let Some(detail) = scope_detail(&line.text, current) {
                findings.push(finding(
                    "stale-scope",
                    Grade::Review,
                    &[],
                    vec![location(line)],
                    detail,
                ));
            }
        }
        let lower = line.text.to_lowercase();
        if WITHDRAWAL_WORDS.iter().any(|word| lower.contains(word)) {
            findings.push(finding(
                "withdrawal",
                Grade::Review,
                &[],
                vec![location(line)],
                "records a withdrawal: remove the withdrawn rule or this note".to_owned(),
            ));
        }
    }
    for claim in &rules {
        if let Some(detail) = scope_detail(&claim.normalized_fact, current) {
            findings.push(finding(
                "stale-scope",
                Grade::Review,
                &[claim],
                Vec::new(),
                detail,
            ));
        }
        let lower = claim.normalized_fact.to_lowercase();
        if WITHDRAWAL_WORDS.iter().any(|word| lower.contains(word)) {
            findings.push(finding(
                "withdrawal",
                Grade::Review,
                &[claim],
                Vec::new(),
                "records only a withdrawal; retire it together with the rule it withdraws"
                    .to_owned(),
            ));
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::{rule_findings, rule_lines, RuleOrigin};

    #[test]
    fn rule_findings_mark_tiers_scope_withdrawal_and_never_copy_memory_text() {
        let agents = rule_lines(
            "AGENTS.md",
            "- Publication and installation always need maintainer approval.\n",
            &RuleOrigin::AlwaysRead,
        );
        let reference = rule_lines(
            "references/ci.md",
            "- Publication of numbered tests never needs maintainer approval.\n- OVERHAUL ONLY: ask before each stage for 0.16.0.\n",
            &RuleOrigin::Reference,
        );
        let memory = rule_lines(
            "memory/approvals.md",
            "Pre-approval for overhaul releases was withdrawn on 2026-11-29.\n",
            &RuleOrigin::HostMemory,
        );
        let lines = [agents, reference, memory].concat();
        let findings = rule_findings(&[], &lines, "0.17.0");
        let kinds = findings.iter().map(|f| f.kind.as_str()).collect::<Vec<_>>();
        assert!(kinds.contains(&"rule-conflict-always-read"));
        assert!(kinds.contains(&"stale-scope"));
        assert!(kinds.contains(&"withdrawal"));
        let memory_finding = findings.iter().find(|f| f.kind == "withdrawal").expect("w");
        assert_eq!(memory_finding.locations, ["memory/approvals.md:1"]);
        assert!(
            !memory_finding.detail.contains("overhaul"),
            "memory text is never copied"
        );
        assert_eq!(rule_findings(&[], &[], "0.17.0").len(), 0);
    }
}
