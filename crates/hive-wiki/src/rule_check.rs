//! Rule checker over instruction files, Hive rule claims and, optionally, host memory
//! (OV170-076 S15). It extends the S8 plan with rule findings: groups of rules on one subject,
//! conflict candidates (an always-read line against a reference line is marked), stale scopes,
//! withdrawal chains. Nothing is changed. Files Hive does not own get `review` findings with a
//! suggested edit location only; host memory findings carry file name and line, never text.

use crate::optimize::{Finding, Grade};
use crate::rag::CanonicalClaim;
use crate::rule_gate::OPPOSITE_OVERLAP_PERMILLE;
use crate::rule_gate::{
    is_rule_record, overlap_permille, shared_meaningful_words, values_differ_pub,
};
use std::collections::{BTreeMap, BTreeSet};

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
    /// For a Markdown heading, the opening lines of its section (what the heading's rule says);
    /// empty for any other item.
    pub context: String,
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
/// Words that make a rule about asking the user.
const QUESTION_WORDS: &[&str] = &["question", "ask", "질문", "묻"];
/// Wording that would weaken the fixed choice-question rule (decision 32).
const CHOICE_WEAKENERS: &[&str] = &[
    "plain text",
    "plain-text",
    "free text",
    "free-text",
    "free-form",
    "open-ended",
    "without options",
    "no options",
    "without choices",
    "글로만",
    "선택지 없이",
    "서술형",
];

/// Whether a rule would weaken the fixed choice-question rule: every user decision is asked
/// with selectable options, and no setting turns that off (decision 32). Known limit: a
/// sentence with "never" or "금지" is skipped as a prohibition, so an inverted sentence such
/// as "never give options" is missed; findings are only `review` candidates.
fn weakens_choice_rule(text: &str) -> bool {
    let lower = text.to_lowercase();
    QUESTION_WORDS.iter().any(|word| lower.contains(word))
        && CHOICE_WEAKENERS.iter().any(|phrase| lower.contains(phrase))
        && !lower.contains("never")
        && !lower.contains("금지")
}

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

/// Whether a line continues the Markdown item above it (indented, not a new item or block).
fn continues_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.len() == line.len() {
        return false;
    }
    let starts_new = trimmed.starts_with(['-', '*', '+', '#', '|', '>', '`'])
        || trimmed.split_once(['.', ')']).is_some_and(|(number, _)| {
            !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
        });
    !starts_new
}

/// Non-empty lines a heading's section opens with, kept as the heading's context.
const HEADING_CONTEXT_LINES: usize = 3;

/// The first [`HEADING_CONTEXT_LINES`] non-empty lines after line `index`, up to the next heading.
fn section_opening(lines: &[&str], index: usize) -> String {
    lines
        .iter()
        .skip(index + 1)
        .map(|line| line.trim())
        .take_while(|line| !line.starts_with('#'))
        .filter(|line| !line.is_empty())
        .take(HEADING_CONTEXT_LINES)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Rule items of `text`: a Markdown item wrapped over several lines is one item reported at
/// its first line, so a rule split by line wrapping is compared whole (S15 review 188-1).
#[must_use]
pub fn rule_lines(path: &str, text: &str, origin: &RuleOrigin) -> Vec<RuleLine> {
    let raw = text.lines().collect::<Vec<_>>();
    let mut items: Vec<(usize, String)> = Vec::new();
    let mut previous_blank = true;
    for (index, line) in text.lines().enumerate() {
        match items.last_mut() {
            Some((_, item)) if !previous_blank && continues_item(line) => {
                item.push(' ');
                item.push_str(line.trim());
            }
            _ => items.push((index + 1, line.trim().to_owned())),
        }
        previous_blank = line.trim().is_empty();
    }
    items
        .into_iter()
        .filter(|(_, item)| {
            let lower = item.to_lowercase();
            item.len() > 12 && RULE_LINE_WORDS.iter().any(|word| lower.contains(word))
        })
        .map(|(line, item)| RuleLine {
            context: if item.starts_with('#') {
                section_opening(&raw, line - 1)
            } else {
                String::new()
            },
            path: path.to_owned(),
            line,
            text: item,
            origin: origin.clone(),
        })
        .collect()
}

const APPROVAL_WAIVED: &[&str] = &[
    "without approval",
    "without another approval",
    "without further approval",
    "without any approval",
    "without asking",
    "no approval",
    "승인 없이",
    "묻지 않고",
    "묻지 않음",
];
const APPROVAL_WORDS: &[&str] = &["approval", "approve", "승인"];
const NEED_WORDS: &[&str] = &["need", "require", "must", "필요", "받아", "받을"];
/// Action stems an approval rule governs; a shared stem ties two approval rules together
/// even when their other words differ (`publication` and `publish`).
const APPROVAL_ACTIONS: &[(&str, &str)] = &[
    ("publi", "publish"),
    ("instal", "install"),
    ("releas", "release"),
    ("merg", "merge"),
    ("deploy", "deploy"),
    ("tag", "tag"),
    ("게시", "publish"),
    ("공개", "publish"),
    ("설치", "install"),
    ("출시", "release"),
    ("배포", "deploy"),
    ("병합", "merge"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalStance {
    Required,
    Waived,
}

/// Text without inline code spans: identifiers such as `gate/release-approval` are names,
/// not actions or approval statements.
fn prose(text: &str) -> String {
    text.split('`')
        .enumerate()
        .filter(|(index, _)| index % 2 == 0)
        .map(|(_, part)| part)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether a need word governs an approval word: up to six words before it, or directly
/// after it (`approval-required`); Korean `승인` followed closely by `필요` or `받`.
fn requires_approval(lower: &str) -> bool {
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    let is_need = |word: &str| NEED_WORDS.iter().any(|need| word.starts_with(need));
    let english = words.iter().enumerate().any(|(index, word)| {
        APPROVAL_WORDS
            .iter()
            .any(|approval| word.starts_with(approval))
            && (words[index.saturating_sub(6)..index]
                .iter()
                .any(|word| is_need(word))
                || words.get(index + 1).is_some_and(|word| is_need(word)))
    });
    english
        || lower.match_indices("승인").any(|(start, _)| {
            let after = lower[start..].chars().take(12).collect::<String>();
            after.contains("필요") || after.contains("받")
        })
}

/// The approval stance of one rule. A rule that both requires approval and waives it already
/// names its own exception, so it takes no side.
fn approval_stance(text: &str) -> Option<ApprovalStance> {
    let lower = prose(text);
    let waived = APPROVAL_WAIVED.iter().any(|phrase| lower.contains(phrase));
    match (waived, requires_approval(&lower)) {
        (true, false) => Some(ApprovalStance::Waived),
        (false, true) => Some(ApprovalStance::Required),
        _ => None,
    }
}

fn approval_actions(text: &str) -> Vec<&'static str> {
    let lower = prose(text);
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    let mut actions = APPROVAL_ACTIONS
        .iter()
        .filter(|(stem, _)| {
            if stem.is_ascii() {
                words.iter().any(|word| word.starts_with(stem))
            } else {
                lower.contains(stem)
            }
        })
        .map(|(_, action)| *action)
        .collect::<Vec<_>>();
    actions.sort_unstable();
    actions.dedup();
    actions
}

/// Actions one text requires approval for and the other waives approval for (S15: the
/// 2026-12-04 case of an always-read approval rule and a reference rule that skipped it).
fn approval_conflict(left: &str, right: &str) -> Vec<&'static str> {
    match (approval_stance(left), approval_stance(right)) {
        (Some(a), Some(b)) if a != b => {
            let right_actions = approval_actions(right);
            approval_actions(left)
                .into_iter()
                .filter(|action| right_actions.contains(action))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Words that put a rule's action early, and words that put it late (timing opposition).
const EARLY_WORDS: &[&str] = &["before", "up front", "beforehand", "먼저", "전에"];
const LATE_WORDS: &[&str] = &[
    "at the end",
    "afterwards",
    "at the very end",
    "끝에",
    "마지막에",
];

/// Text without the Markdown marker that starts it: heading hashes, a bullet, an ordered-list
/// number or bold stars. A list number is position, not a value two rules can disagree on.
fn comparable(text: &str) -> String {
    let mut rest = text.trim_start_matches('#').trim_start();
    if let Some(after) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        rest = after;
    }
    if let Some((number, after)) = rest.split_once(['.', ')']) {
        if !number.is_empty() && number.len() <= 3 && number.chars().all(|c| c.is_ascii_digit()) {
            rest = after.trim_start();
        }
    }
    rest.replace("**", "")
}

/// A negating word that, after a comma, starts a new clause of its own ("…, never …").
const CLAUSE_NEGATIONS: &[&str] = &["never", "not", "no", "nor"];
/// A joining word that starts a new clause when a negating word follows ("…, and never …").
/// Without one, a comma list stays inside its clause, under the clause's own negation.
const CLAUSE_JOINERS: &[&str] = &["and", "but", "or"];

/// Sentences and clauses of a rule, so a line that adds a second rule is compared part by part
/// instead of by its total count of negations ("never A, and never B" holds two negations).
/// A clause ends at a sentence end, a semicolon, or a comma that starts a negated clause.
fn clauses(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        current.push(character);
        let next_words = || {
            text[index + character.len_utf8()..]
                .split_whitespace()
                .take(2)
                .map(|word| {
                    word.trim_matches(|c: char| !c.is_alphanumeric())
                        .to_lowercase()
                })
                .collect::<Vec<_>>()
        };
        let starts_negated_clause = || {
            let words = next_words();
            let word = |at: usize| words.get(at).map_or("", String::as_str);
            CLAUSE_NEGATIONS.contains(&word(0))
                || (CLAUSE_JOINERS.contains(&word(0)) && CLAUSE_NEGATIONS.contains(&word(1)))
        };
        let ends = matches!(character, ';' | '。')
            || (matches!(character, '.' | '!' | '?')
                && characters
                    .peek()
                    .is_none_or(|(_, next)| next.is_whitespace()))
            || (character == ','
                && characters
                    .peek()
                    .is_some_and(|(_, next)| next.is_whitespace())
                && starts_negated_clause());
        if ends {
            parts.push(std::mem::take(&mut current));
        }
    }
    parts.push(current);
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Both clauses name numbers and neither set holds the other: one rule says 3, the other 5.
/// A clause that names fewer numbers only narrows or details the other.
fn numbers_disagree(left: &BTreeSet<String>, right: &BTreeSet<String>) -> bool {
    !left.is_empty() && !right.is_empty() && !left.is_subset(right) && !right.is_subset(left)
}

/// What the comparison needs from one clause, computed once.
struct Clause {
    words: BTreeSet<String>,
    numbers: BTreeSet<String>,
    negated: bool,
}

/// What the comparison needs from one instruction line, computed once per line.
struct Prepared {
    words: BTreeSet<String>,
    clauses: Vec<Clause>,
    early: bool,
    late: bool,
}

fn prepare(line: &RuleLine) -> Prepared {
    let text = comparable(&line.text);
    let lower = format!("{text} {}", line.context).to_lowercase();
    Prepared {
        words: crate::rule_gate::word_set(&text),
        clauses: clauses(&text)
            .iter()
            .map(|clause| Clause {
                words: crate::rule_gate::word_set(clause),
                numbers: crate::rule_gate::numbers(clause),
                negated: crate::rule_gate::negated(clause),
            })
            .collect(),
        early: EARLY_WORDS.iter().any(|word| lower.contains(word)),
        late: LATE_WORDS.iter().any(|word| lower.contains(word)),
    }
}

/// Shared words enough to be about the same thing: overlap and at least two words.
fn related(left: &BTreeSet<String>, right: &BTreeSet<String>) -> bool {
    let (permille, shared) = crate::rule_gate::overlap(left, right);
    permille >= OPPOSITE_OVERLAP_PERMILLE && shared >= 2
}

/// Two instruction lines of different files that may disagree (OV170-077 PR 7). The lines
/// must share words as a whole, and then either
/// - one clause of each shares words with a different negation, or with numbers that disagree
///   (the line total no longer counts: a line that adds a second rule is not a conflict);
/// - or one line puts the action early and the other late. A heading reads with its section's
///   opening, so "### Ask once" over "Before I build, …" is early.
fn lines_disagree(left: &Prepared, right: &Prepared) -> bool {
    if !related(&left.words, &right.words) {
        return false;
    }
    // Each clause meets only the other line's clause most like it, so two lines that say the
    // same things do not pair one's first clause with the other's second.
    let clause_pair = |from: &Prepared, to: &Prepared| {
        from.clauses.iter().any(|one| {
            to.clauses
                .iter()
                .map(|other| (crate::rule_gate::overlap(&one.words, &other.words), other))
                .max_by_key(|((permille, shared), _)| (*permille, *shared))
                .is_some_and(|((permille, shared), other)| {
                    permille >= OPPOSITE_OVERLAP_PERMILLE
                        && shared >= 2
                        && (one.negated != other.negated
                            || numbers_disagree(&one.numbers, &other.numbers))
                })
        })
    };
    let clause_pair = clause_pair(left, right) || clause_pair(right, left);
    clause_pair
        || (left.early && !left.late && right.late && !right.early)
        || (left.late && !left.early && right.early && !right.late)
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
pub fn rule_findings(
    claims: &[CanonicalClaim],
    lines: &[RuleLine],
    current_version: Option<&str>,
) -> Vec<Finding> {
    rule_findings_for(claims, lines, current_version, None)
}

/// Whether an instruction line is compared with a stored rule (cross-project PR-C rule rot).
/// With `owner`, the collection whose project the instruction files belong to, the files are
/// checked against global and shared rules and that project's own rules, never against another
/// project's private rules. Host memory lines are the user's own and meet every rule.
fn compared(line: &RuleLine, claim: &CanonicalClaim, owner: Option<&str>) -> bool {
    line.origin == RuleOrigin::HostMemory
        || owner.is_none_or(|owner| {
            claim.collection_id == owner
                || claim.collection_id == crate::collection::USER_ROOT_COLLECTION_ID
                || claim.visibility == crate::rag::RagVisibility::Shared
        })
}

/// [`rule_findings`] for instruction files owned by the `owner` collection's project: they are
/// checked against that project's rules and global or shared ones (cross-project PR-C).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn rule_findings_for(
    claims: &[CanonicalClaim],
    lines: &[RuleLine],
    current_version: Option<&str>,
    owner: Option<&str>,
) -> Vec<Finding> {
    // A version in a user's rule usually names their own project or another tool, so versions
    // are compared only against a version the caller names (S15 review 188-2).
    let current = current_version.and_then(parse_version);
    let rules = claims
        .iter()
        .filter(|claim| !crate::rag::is_retired(claim))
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
    let prepared = lines.iter().map(prepare).collect::<Vec<_>>();
    for (index, line) in lines.iter().enumerate() {
        for (offset, other) in lines[index + 1..].iter().enumerate() {
            let tier = matches!(
                (&line.origin, &other.origin),
                (RuleOrigin::AlwaysRead, RuleOrigin::Reference)
                    | (RuleOrigin::Reference, RuleOrigin::AlwaysRead)
            );
            let actions = approval_conflict(&line.text, &other.text);
            if !actions.is_empty() {
                findings.push(finding(
                    "rule-approval-scope",
                    Grade::Review,
                    &[],
                    vec![location(line), location(other)],
                    format!(
                        "one rule requires approval and the other waives it for `{}`{}; make the narrower rule name its exception in the owning file",
                        actions.join("`, `"),
                        if tier { " (always-read against reference)" } else { "" }
                    ),
                ));
            }
            // Within one file the owner already reads both lines together; the word-overlap
            // conflict check compares across files only.
            if line.path == other.path {
                continue;
            }
            if lines_disagree(&prepared[index], &prepared[index + 1 + offset]) {
                findings.push(finding(
                    if tier { "rule-conflict-always-read" } else { "rule-conflict" },
                    Grade::Review,
                    &[],
                    vec![location(line), location(other)],
                    "shared words with a different number or negation; edit the file that does not own the rule".to_owned(),
                ));
            }
        }
        for claim in rules.iter().filter(|claim| compared(line, claim, owner)) {
            let actions = approval_conflict(&line.text, &claim.normalized_fact);
            if !actions.is_empty() {
                findings.push(finding(
                    "rule-approval-scope",
                    Grade::Review,
                    &[claim],
                    vec![location(line)],
                    format!(
                        "an instruction line and a stored rule disagree on approval for `{}`; decide which one wins",
                        actions.join("`, `")
                    ),
                ));
            }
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
        // Host memory lines are checked too: the detail is fixed wording, never their text.
        if let Some(detail) = scope_detail(&line.text, current) {
            findings.push(finding(
                "stale-scope",
                Grade::Review,
                &[],
                vec![location(line)],
                detail,
            ));
        }
        if weakens_choice_rule(&line.text) {
            findings.push(finding(
                "fixed-rule-weakened",
                Grade::Review,
                &[],
                vec![location(line)],
                "asks for questions without selectable options; the fixed choice-question rule always wins, so reword or remove this line".to_owned(),
            ));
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
        if weakens_choice_rule(&claim.normalized_fact) {
            findings.push(finding(
                "fixed-rule-weakened",
                Grade::Review,
                &[claim],
                Vec::new(),
                "asks for questions without selectable options; the fixed choice-question rule always wins, so retire or rewrite this fact".to_owned(),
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

    /// `AGENTS.md` and the CI reference before PR #177, wrapped exactly as they were.
    const AGENTS_BEFORE_177: &str = "- Stable tags, protected main integration, publication and installation need current version-specific\n  maintainer approval. Release/ship/continue/all todos authorize at most implementation, verification\n  and numbered public tests. New product bytes after stable require a newer version and its test.1.\n- Use the active version for product work.\n";
    const REFERENCE_BEFORE_177: &str = "- At a completed user-authorized product milestone, automatically create, publish, and accept one\n  next numbered test without another approval; intermediate commits never publish. Stable remains\n  version-specific and explicit.\n";

    fn kinds(findings: &[crate::optimize::Finding]) -> Vec<&str> {
        findings.iter().map(|f| f.kind.as_str()).collect()
    }

    #[test]
    fn wrapped_items_are_one_rule_at_their_first_line() {
        let lines = rule_lines("AGENTS.md", AGENTS_BEFORE_177, &RuleOrigin::AlwaysRead);
        assert_eq!(lines.len(), 1, "the unwrapped second item has no rule word");
        assert_eq!(lines[0].line, 1);
        assert!(lines[0]
            .text
            .contains("need current version-specific maintainer approval"));
    }

    #[test]
    fn the_2026_12_04_approval_case_is_caught() {
        let lines = [
            rule_lines("AGENTS.md", AGENTS_BEFORE_177, &RuleOrigin::AlwaysRead),
            rule_lines(
                ".agents/directives/references/ci-and-candidates.md",
                REFERENCE_BEFORE_177,
                &RuleOrigin::Reference,
            ),
        ]
        .concat();
        let findings = rule_findings(&[], &lines, None);
        let found = findings
            .iter()
            .find(|f| f.kind == "rule-approval-scope")
            .expect("the incident shape is reported");
        assert_eq!(
            found.locations,
            [
                "AGENTS.md:1",
                ".agents/directives/references/ci-and-candidates.md:1"
            ]
        );
        assert!(found.detail.contains("`publish`"));
        assert!(found.detail.contains("always-read against reference"));
    }

    #[test]
    fn a_rule_naming_its_own_exception_and_code_names_take_no_side() {
        let lines = [
            rule_lines(
                "AGENTS.md",
                "- Stable publication needs maintainer approval. A numbered test is published\n  without asking when every check passes.\n",
                &RuleOrigin::AlwaysRead,
            ),
            rule_lines(
                "references/rules.md",
                "- Boundary IDs such as `gate/release-approval` mark rules that need the user's approval.\n- Publish numbered tests without approval.\n",
                &RuleOrigin::Reference,
            ),
        ]
        .concat();
        assert!(!kinds(&rule_findings(&[], &lines, None)).contains(&"rule-approval-scope"));
    }

    #[test]
    fn negation_conflict_marks_the_always_read_tier() {
        let lines = [
            rule_lines(
                "AGENTS.md",
                "- Publication and installation always need maintainer approval.\n",
                &RuleOrigin::AlwaysRead,
            ),
            rule_lines(
                "references/ci.md",
                "- Publication of numbered tests never needs maintainer approval.\n",
                &RuleOrigin::Reference,
            ),
        ]
        .concat();
        assert!(kinds(&rule_findings(&[], &lines, None)).contains(&"rule-conflict-always-read"));
    }

    fn conflicts(left: (&str, &str), right: (&str, &str)) -> bool {
        let lines = [
            rule_lines(left.0, left.1, &RuleOrigin::Reference),
            rule_lines(right.0, right.1, &RuleOrigin::Reference),
        ]
        .concat();
        kinds(&rule_findings(&[], &lines, None)).contains(&"rule-conflict")
    }

    #[test]
    fn list_numbers_and_repeated_lines_are_not_conflicts() {
        // An ordered-list number is position, not a value (OV170-077 PR 7).
        assert!(!conflicts(
            (
                "a.md",
                "1. Run `hive run checkpoint --help`. If unavailable, report it as unsupported.\n"
            ),
            (
                "b.md",
                "3. Run `hive judge package --help`. If unavailable, report it as unsupported.\n"
            ),
        ));
        // The same line in two copies: each clause meets its own twin.
        let copy = "- Use it for new pages. Never use it on an existing design unless the user names it.\n";
        assert!(!conflicts(("a.md", copy), ("b.md", copy)));
        // "never A, and never B" holds two negations; the clause, not the line, is compared.
        assert!(!conflicts(
            (
                "a.md",
                "- Never select or invoke OMX/OMC, and never switch to another owner mid-run.\n"
            ),
            ("b.md", "- Never select or invoke OMX/OMC.\n"),
        ));
        // Fewer numbers only narrow the rule.
        assert!(!conflicts(
            (
                "a.md",
                "- Preserve every 0.8.x owner and every v0.9 owner pinned by a run.\n"
            ),
            (
                "b.md",
                "- Preserve any owner pinned by a run, including a 0.8.x owner.\n"
            ),
        ));
    }

    #[test]
    fn clause_negation_numbers_and_timing_still_conflict() {
        assert!(conflicts(
            ("a.md", "- Ask before deleting a backup. Keep its log.\n"),
            ("b.md", "- Never ask before deleting a backup.\n"),
        ));
        assert!(conflicts(
            ("a.md", "- Always keep the latest 3 knowledge backups.\n"),
            ("b.md", "- Always keep the latest 5 knowledge backups.\n"),
        ));
        // A heading reads with its section's opening: "Before I build" is early.
        assert!(conflicts(
            (
                "design.md",
                "### 1. Ask once\n\nOne message, even on a short prompt:\n\n> Before I build, four things.\n",
            ),
            ("auto.md", "4. **Ask once, at the end.** Finish with:\n"),
        ));
        assert!(!conflicts(
            (
                "design.md",
                "### 1. Ask once\n\nOne message with four things.\n"
            ),
            ("auto.md", "4. **Ask once, at the end.** Finish with:\n"),
        ));
    }

    /// The 58 candidates of the shipped harness before PR 7, labelled once: both real
    /// conflicts stay found and the false ones drop (precision target in OV170-077 PR 7).
    #[test]
    fn labelled_shipped_candidates_keep_the_real_conflicts() {
        use super::RuleLine;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/rule-check/shipped-candidates-0.17.0.json");
        let fixture: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).expect("fixture")).expect("JSON");
        let line = |side: &serde_json::Value| RuleLine {
            path: side["path"].as_str().expect("path").to_owned(),
            line: usize::try_from(side["line"].as_u64().expect("line")).expect("line"),
            text: side["text"].as_str().expect("text").to_owned(),
            context: side["context"].as_str().expect("context").to_owned(),
            origin: RuleOrigin::Reference,
        };
        let (mut real, mut found, mut false_kept) = (0, 0, 0);
        for pair in fixture["pairs"].as_array().expect("pairs") {
            let lines = [line(&pair["a"]), line(&pair["b"])];
            let flagged = kinds(&rule_findings(&[], &lines, None)).contains(&"rule-conflict");
            if pair["label"] == "conflict" {
                real += 1;
                found += usize::from(flagged);
            } else {
                false_kept += usize::from(flagged);
            }
        }
        assert_eq!((real, found), (2, 2), "every real conflict is still found");
        assert!(false_kept <= 3, "false candidates kept: {false_kept} of 56");
    }

    #[test]
    fn a_rule_that_weakens_the_fixed_choice_rule_is_reported() {
        let lines = rule_lines(
            "AGENTS.md",
            "- Always ask the user as a plain text question without options.
- Never ask a plain text question without options.
- Ask every decision as a choice question.
",
            &RuleOrigin::AlwaysRead,
        );
        let findings = rule_findings(&[], &lines, None);
        let weakened = findings
            .iter()
            .filter(|f| f.kind == "fixed-rule-weakened")
            .collect::<Vec<_>>();
        assert_eq!(
            weakened.len(),
            1,
            "only the weakening line, not the one that forbids it"
        );
        assert_eq!(weakened[0].locations, ["AGENTS.md:1"]);
    }

    #[test]
    fn versions_are_compared_only_against_a_named_version() {
        let lines = rule_lines(
            "AGENTS.md",
            "- Always use library 0.9.1 for parsing.\n",
            &RuleOrigin::AlwaysRead,
        );
        assert!(!kinds(&rule_findings(&[], &lines, None)).contains(&"stale-scope"));
        assert!(kinds(&rule_findings(&[], &lines, Some("0.17.0"))).contains(&"stale-scope"));
    }

    #[test]
    fn host_memory_findings_never_copy_text() {
        let memory = rule_lines(
            "memory/approvals.md",
            "Pre-approval for overhaul releases was withdrawn on 2026-11-29.\nOVERHAUL ONLY: ask before each stage.\n",
            &RuleOrigin::HostMemory,
        );
        let findings = rule_findings(&[], &memory, None);
        let withdrawal = findings.iter().find(|f| f.kind == "withdrawal").expect("w");
        assert_eq!(withdrawal.locations, ["memory/approvals.md:1"]);
        let scope = findings
            .iter()
            .find(|f| f.kind == "stale-scope")
            .expect("s");
        assert_eq!(scope.locations, ["memory/approvals.md:2"]);
        for finding in &findings {
            assert!(
                !finding.detail.to_lowercase().contains("overhaul"),
                "memory text is never copied"
            );
        }
        assert_eq!(rule_findings(&[], &[], None).len(), 0);
    }

    fn rule_claim(collection: &str, visibility: &str) -> crate::rag::CanonicalClaim {
        serde_json::from_value(serde_json::json!({
            "claim_id": format!("claim-{collection}"), "claim_key": "publish", "collection_id": collection,
            "locator": format!(".hive/knowledge/Claims/{collection}/claim-{collection}.md"),
            "kind": "convention", "status": "user-stated", "visibility": visibility,
            "normalized_fact": "Publication of numbered tests never needs maintainer approval.",
            "provenance": {"source_kind": "user-statement", "summary": "s", "locator": "l",
                "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"},
            "revision": 1, "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        }))
        .expect("claim")
    }

    /// Cross-project PR-C: a project's instruction files meet its own rules and global or shared
    /// ones, never another project's private rules; host memory meets every rule.
    #[test]
    fn instruction_files_meet_only_their_projects_rules() {
        use super::rule_findings_for;
        let agents = rule_lines(
            "AGENTS.md",
            "- Publication always needs maintainer approval.\n",
            &RuleOrigin::AlwaysRead,
        );
        let linked = |claim: crate::rag::CanonicalClaim, lines: &[super::RuleLine]| {
            rule_findings_for(&[claim], lines, None, Some("project-a"))
                .iter()
                .filter(|finding| !finding.claim_ids.is_empty())
                .count()
        };
        assert!(linked(rule_claim("project-a", "project-private"), &agents) > 0);
        assert!(linked(rule_claim("user-root", "shared"), &agents) > 0);
        assert!(linked(rule_claim("project-b", "shared"), &agents) > 0);
        assert_eq!(
            linked(rule_claim("project-b", "project-private"), &agents),
            0
        );
        let memory = rule_lines(
            "memory/a.md",
            "- Publication always needs maintainer approval.\n",
            &RuleOrigin::HostMemory,
        );
        assert!(linked(rule_claim("project-b", "project-private"), &memory) > 0);
        assert_ne!(
            rule_findings(&[rule_claim("project-b", "project-private")], &agents, None).len(),
            0
        );
    }
}
