//! Claim lifetime, pinned rules and search aliases at the CLI boundary (OV170-076 S7).
//!
//! A temporary instruction carries its end date and disappears from every lookup the day after.
//! A fact with a review date stays searchable on request but leaves the automatic context once
//! the date passes. Lookups read the lifetime from the hit's canonical claim file, so the
//! disposable index schema does not change.

use super::{Path, WikiError};
use hive_wiki::rag::{
    parse_claim_markdown, AssertionStatus, CanonicalClaim, ClaimLifetime, RememberRequest,
    MAX_PINNED_BYTES, MAX_PINNED_CLAIMS,
};
use serde_json::Value;

/// Environment override of "today" (YYYY-MM-DD) for reproducible tests and measurements.
pub(super) const TODAY_OVERRIDE: &str = "HIVE_KNOWLEDGE_TODAY";

/// Words that mark a one-time instruction, which needs an end date to be recorded.
const ONE_TIME_WORDS: &[&str] = &[
    "today only",
    "this time only",
    "just this once",
    "only this time",
    "for now only",
    "오늘만",
    "이번만",
    "이번 한 번",
    "당분간만",
];
/// Relative dates that lose their meaning later unless a real date is recorded with them.
const RELATIVE_DATE_WORDS: &[&str] = &[
    "today",
    "tomorrow",
    "this week",
    "next week",
    "오늘",
    "내일",
    "이번 주",
    "다음 주",
];

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Today's date, `YYYY-MM-DD` in UTC, unless [`TODAY_OVERRIDE`] names one.
pub(super) fn today() -> String {
    std::env::var(TODAY_OVERRIDE)
        .ok()
        .filter(|value| value.len() == 10)
        .unwrap_or_else(|| {
            hive_core::workspace::civil_date(i64::try_from(now_seconds() / 86_400).unwrap_or(0))
        })
}

pub(super) fn recorded_at() -> String {
    let seconds = now_seconds();
    let day = hive_core::workspace::civil_date(i64::try_from(seconds / 86_400).unwrap_or(0));
    let rest = seconds % 86_400;
    format!(
        "{day}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// One lifetime field of a remember request: keep the stored value, clear it, or set it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Field<T> {
    #[default]
    Keep,
    Clear,
    Set(T),
}

impl<T: Clone> Field<T> {
    fn apply(&self, stored: Option<T>) -> Option<T> {
        match self {
            Self::Keep => stored,
            Self::Clear => None,
            Self::Set(value) => Some(value.clone()),
        }
    }
}

/// The lifetime options of one remember request (S7). A field that is not given keeps the
/// stored value, so adding an alias never unpins a rule or drops an end date.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LifetimePatch {
    review_after: Field<String>,
    expires_at: Field<String>,
    aliases: Field<Vec<String>>,
    pinned: Field<bool>,
}

fn date_field(name: &str, value: Option<&str>) -> Result<Field<String>, WikiError> {
    match value {
        None => Ok(Field::Keep),
        Some("none") => Ok(Field::Clear),
        Some(day) => {
            let probe = ClaimLifetime {
                review_after: Some(day.to_owned()),
                ..ClaimLifetime::default()
            };
            hive_wiki::rag::validate_lifetime(&probe).map_err(|_| {
                WikiError::InvalidInput(format!(
                    "{name} takes a date such as 2026-12-31, or none to clear it"
                ))
            })?;
            Ok(Field::Set(day.to_owned()))
        }
    }
}

/// Parse lifetime options: dates or `none`, aliases `a,b` or `none`, pin `yes` or `no`.
pub(super) fn parse_patch(
    review_after: Option<&str>,
    expires_at: Option<&str>,
    aliases: Option<&str>,
    pinned: Option<&str>,
) -> Result<LifetimePatch, WikiError> {
    let aliases = match aliases {
        None => Field::Keep,
        Some("none") => Field::Clear,
        Some(value) => Field::Set(
            value
                .split(',')
                .map(str::trim)
                .filter(|alias| !alias.is_empty())
                .map(str::to_owned)
                .collect(),
        ),
    };
    let pinned = match pinned {
        None => Field::Keep,
        Some("yes") => Field::Set(true),
        Some("no") => Field::Clear,
        Some(_) => return Err(WikiError::InvalidInput("--pin takes yes or no".to_owned())),
    };
    Ok(LifetimePatch {
        review_after: date_field("--review-after", review_after)?,
        expires_at: date_field("--expires-at", expires_at)?,
        aliases,
        pinned,
    })
}

/// Apply a patch to the stored lifetime. Unchanged metadata is inherited as is (also by a
/// same-key replacement); cleared metadata becomes an empty lifetime, which the planner reads
/// as "remove". `None` means there is nothing to record or remove.
pub(super) fn merge(
    stored: Option<&ClaimLifetime>,
    patch: &LifetimePatch,
) -> Result<Option<ClaimLifetime>, WikiError> {
    let base = stored.cloned().unwrap_or_default();
    let mut next = ClaimLifetime {
        recorded_at: base.recorded_at.clone(),
        review_after: patch.review_after.apply(base.review_after.clone()),
        expires_at: patch.expires_at.apply(base.expires_at.clone()),
        aliases: patch
            .aliases
            .apply(Some(base.aliases.clone()))
            .unwrap_or_default(),
        pinned: patch.pinned.apply(Some(base.pinned)).unwrap_or(false),
        // Recording the fact again confirms it and lifts any deprecation (S9).
        reconfirmed_at: None,
        deprecated: None,
        // Only `cloud keep-here --answer no` removes it (OV170-428).
        keep_here: base.keep_here,
    };
    if next.is_unused() {
        return Ok(stored.map(|_| ClaimLifetime::default()));
    }
    if Some(&next) != stored {
        next.recorded_at = Some(recorded_at());
    }
    hive_wiki::rag::validate_lifetime(&next)
        .map_err(|error| WikiError::InvalidInput(error.to_string()))?;
    Ok(Some(next))
}

/// The active stored claim a request restates or replaces, for lifetime inheritance.
pub(super) fn stored_for<'a>(
    claims: &'a [CanonicalClaim],
    request: &RememberRequest,
) -> Option<&'a CanonicalClaim> {
    claims.iter().find(|claim| {
        request.supersedes.contains(&claim.claim_id)
            || (claim.collection_id == request.collection_id
                && claim.status != AssertionStatus::Superseded
                && claim.claim_key == request.claim_key)
    })
}

/// Whether a claim's end date has passed. A day of slack keeps an end date valid until it has
/// ended in every time zone, so a temporary instruction never ends early (decision 6-1).
pub(super) fn ended(claim: &CanonicalClaim) -> bool {
    let cutoff = cutoff_day();
    claim
        .lifetime
        .as_ref()
        .and_then(|lifetime| lifetime.expires_at.as_deref())
        .is_some_and(|end| end < cutoff.as_str())
}

/// The last day that has ended everywhere: today (UTC, or the override) minus one day.
pub(super) fn cutoff_day() -> String {
    day_before(&today())
}

/// The day before `day` (`YYYY-MM-DD`).
pub(super) fn day_before(day: &str) -> String {
    hive_core::workspace::civil_date(days_from_civil(day).unwrap_or(0) - 1)
}

pub(super) fn days_from_civil(day: &str) -> Option<i64> {
    let year: i64 = day.get(0..4)?.parse().ok()?;
    let month: i64 = day.get(5..7)?.parse().ok()?;
    let date: i64 = day.get(8..10)?.parse().ok()?;
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + date - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// Refuse a one-time instruction without an end date; warn about an unanchored relative date.
pub(super) fn check_time_words(request: &RememberRequest) -> Result<Option<String>, WikiError> {
    let lower = request.normalized_fact.to_lowercase();
    let lifetime = request.lifetime.as_ref();
    let expires = lifetime.and_then(|lifetime| lifetime.expires_at.as_ref());
    if expires.is_none() && ONE_TIME_WORDS.iter().any(|word| lower.contains(word)) {
        return Err(WikiError::InvalidInput(
            "a one-time instruction is not durable knowledge: record it only with --expires-at <date> (or `expires_at` in a batch), or do not record it".to_owned(),
        ));
    }
    let dated =
        expires.is_some() || lifetime.is_some_and(|lifetime| lifetime.review_after.is_some());
    if !dated && RELATIVE_DATE_WORDS.iter().any(|word| lower.contains(word)) {
        return Ok(Some(
            "the fact uses a relative date (today, tomorrow, this week); rewrite it with the real date or add --expires-at/--review-after".to_owned(),
        ));
    }
    Ok(None)
}

/// Refuse a pin beyond the limit of pinned rules per collection (decision 19).
pub(super) fn check_pins(
    claims: &[CanonicalClaim],
    request: &RememberRequest,
) -> Result<(), WikiError> {
    if !request
        .lifetime
        .as_ref()
        .is_some_and(|lifetime| lifetime.pinned)
    {
        return Ok(());
    }
    let pinned = claims
        .iter()
        .filter(|claim| {
            claim.collection_id == request.collection_id
                && !hive_wiki::rag::is_retired(claim)
                && claim.claim_key != request.claim_key
                && claim
                    .lifetime
                    .as_ref()
                    .is_some_and(|lifetime| lifetime.pinned)
        })
        .collect::<Vec<_>>();
    let bytes = pinned
        .iter()
        .map(|claim| claim.normalized_fact.len())
        .sum::<usize>()
        + request.normalized_fact.len();
    if pinned.len() + 1 > MAX_PINNED_CLAIMS || bytes > MAX_PINNED_BYTES {
        let keys = pinned
            .iter()
            .map(|claim| claim.claim_key.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(WikiError::InvalidInput(format!(
            "pinned rules are limited to {MAX_PINNED_CLAIMS} and {MAX_PINNED_BYTES} bytes together; ask the user which one to unpin (pinned now: {keys})"
        )));
    }
    Ok(())
}

/// Pinned rules of a collection, newest revision first.
pub(super) fn pinned_rules(claims: &[CanonicalClaim], collection_id: &str) -> Vec<String> {
    let mut pinned = claims
        .iter()
        .filter(|claim| {
            claim.collection_id == collection_id
                && !hive_wiki::rag::is_retired(claim)
                && claim
                    .lifetime
                    .as_ref()
                    .is_some_and(|lifetime| lifetime.pinned)
        })
        .collect::<Vec<_>>();
    pinned.sort_by_key(|claim| std::cmp::Reverse(claim.revision));
    pinned
        .into_iter()
        .take(MAX_PINNED_CLAIMS)
        .map(|claim| claim.normalized_fact.clone())
        .collect()
}

/// Most project collections whose pinned rules join one session's context.
const MAX_PIN_PROJECTS: usize = 3;

/// Pinned rules for one session folder (OV170-107): the user-wide ones and those of the nearest
/// catalog project(s) the folder belongs to. A pinned rule is one the user marked to keep at all
/// times, so hooks add these on every prompt instead of waiting for a search to match them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SessionPins {
    pub(super) global: Vec<String>,
    pub(super) project: Vec<String>,
}

impl SessionPins {
    /// Whether no rule is pinned.
    pub(super) fn is_empty(&self) -> bool {
        self.global.is_empty() && self.project.is_empty()
    }

    /// Whether `text` is one of the pinned rules, so a search hit is not shown twice.
    pub(super) fn contains(&self, text: &str) -> bool {
        let text = text.trim();
        self.global
            .iter()
            .chain(&self.project)
            .any(|rule| rule.trim() == text)
    }

    /// All pinned rules, user-wide first.
    pub(super) fn all(&self) -> Vec<String> {
        self.global.iter().chain(&self.project).cloned().collect()
    }

    /// The block the prompt hook adds before its search hits, or `None` without pins.
    pub(super) fn block(&self) -> Option<String> {
        use std::fmt::Write as _;
        if self.is_empty() {
            return None;
        }
        let mut text = String::from(
            "Pinned rules the user marked to keep at all times (Aigent Hive). Follow them on every turn unless the current request says otherwise:\n",
        );
        for rule in &self.global {
            let _ = writeln!(text, "- {}", rule.replace('\n', " ").trim());
        }
        if !self.project.is_empty() {
            text.push_str("Pinned rules of this project:\n");
            for rule in &self.project {
                let _ = writeln!(text, "- {}", rule.replace('\n', " ").trim());
            }
        }
        Some(text)
    }
}

/// Read the session's pinned rules; a collection that cannot be read adds none.
pub(super) fn session_pins(store: &hive_wiki::store::RagStore, projects: &[String]) -> SessionPins {
    let pins = |collection: &str| {
        store.load_collection_claims(collection).map_or_else(
            |_| Vec::new(),
            |claims| {
                // An ended temporary instruction is never a pinned rule (decision 6-1).
                let live = claims
                    .into_iter()
                    .filter(|claim| !ended(claim))
                    .collect::<Vec<_>>();
                pinned_rules(&live, collection)
            },
        )
    };
    let global = pins(super::USER_ROOT_COLLECTION_ID);
    let mut project = Vec::new();
    for collection in projects
        .iter()
        .filter(|collection| collection.as_str() != super::USER_ROOT_COLLECTION_ID)
        .take(MAX_PIN_PROJECTS)
    {
        for rule in pins(collection) {
            if !global.contains(&rule) && !project.contains(&rule) {
                project.push(rule);
            }
        }
    }
    SessionPins { global, project }
}

fn hit_lifetime(user_root: &Path, locator: &str) -> Option<ClaimLifetime> {
    let file = locator.split('#').next()?;
    if !file.starts_with(".hive/knowledge/Claims/") || file.contains("..") {
        return None;
    }
    let text = std::fs::read_to_string(user_root.join(file)).ok()?;
    parse_claim_markdown(file, &text).ok()?.lifetime
}

/// Apply lifetimes to retrieval hits: drop ended temporary instructions everywhere; for the
/// automatic context also drop facts past their review date, otherwise mark them `review_due`.
/// Returns how many hits were dropped.
pub(super) fn apply_to_hits(user_root: &Path, result: &mut Value, automatic: bool) -> usize {
    let today = cutoff_day();
    let Some(hits) = result.get_mut("hits").and_then(Value::as_array_mut) else {
        return 0;
    };
    let before = hits.len();
    hits.retain_mut(|hit| {
        if hit["item_kind"] != "claim" {
            return true;
        }
        let Some(lifetime) = hit["locator"]
            .as_str()
            .and_then(|locator| hit_lifetime(user_root, locator))
        else {
            return true;
        };
        if lifetime
            .expires_at
            .as_deref()
            .is_some_and(|end| end < today.as_str())
        {
            return false;
        }
        if lifetime
            .review_after
            .as_deref()
            .is_some_and(|review| review < today.as_str())
        {
            if automatic {
                return false;
            }
            hit["review_due"] = Value::Bool(true);
        }
        true
    });
    let dropped = before - hits.len();
    // Zero is omitted, like `stale_hits_dropped`, so unchanged results keep their bytes.
    if dropped > 0 {
        if let Some(object) = result.as_object_mut() {
            object.insert("lifetime_hits_dropped".to_owned(), Value::from(dropped));
        }
    }
    dropped
}

#[cfg(test)]
mod tests {
    #[test]
    fn another_setting_leaves_the_mark() {
        let marked = hive_wiki::rag::ClaimLifetime {
            keep_here: true,
            ..hive_wiki::rag::ClaimLifetime::default()
        };
        let next = super::merge(Some(&marked), &super::LifetimePatch::default()).expect("merge");
        assert!(next.expect("lifetime").keep_here);
    }

    use super::{check_time_words, merge, parse_patch, LifetimePatch};
    use hive_wiki::rag::ClaimLifetime;
    use hive_wiki::rag::RememberRequest;

    fn request(fact: &str, lifetime: Option<hive_wiki::rag::ClaimLifetime>) -> RememberRequest {
        serde_json::from_value::<RememberRequest>(serde_json::json!({
            "collection_id": "user-root", "claim_key": "k", "locator": "x.md",
            "kind": "preference", "status": "user-stated", "visibility": "shared",
            "normalized_fact": fact,
            "provenance": {"source_kind": "user-statement", "summary": "s", "locator": "l", "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"},
        }))
        .map(|mut request| {
            request.lifetime = lifetime;
            request
        })
        .expect("request")
    }

    #[test]
    fn patches_keep_unnamed_fields_and_clear_on_request() {
        let pinned_ending = ClaimLifetime {
            recorded_at: Some("2026-12-01T00:00:00Z".to_owned()),
            expires_at: Some("2026-12-31".to_owned()),
            pinned: true,
            ..ClaimLifetime::default()
        };
        // Adding an alias keeps the pin and the end date.
        let alias = parse_patch(None, None, Some("폰트"), None).expect("patch");
        let merged = merge(Some(&pinned_ending), &alias)
            .expect("merge")
            .expect("some");
        assert!(merged.pinned);
        assert_eq!(merged.expires_at.as_deref(), Some("2026-12-31"));
        assert_eq!(merged.aliases, ["폰트"]);
        // Nothing given inherits everything unchanged (also for a same-key replacement).
        let keep = merge(Some(&pinned_ending), &LifetimePatch::default()).expect("keep");
        assert_eq!(keep.as_ref(), Some(&pinned_ending));
        // --pin no and a cleared date really remove them.
        let unpin = parse_patch(None, Some("none"), None, Some("no")).expect("patch");
        let cleared = merge(Some(&pinned_ending), &unpin)
            .expect("clear")
            .expect("signal");
        assert!(
            cleared.is_unused(),
            "an empty lifetime asks the planner to remove it"
        );
        assert_eq!(merge(None, &LifetimePatch::default()).expect("none"), None);
        assert!(parse_patch(Some("next month"), None, None, None).is_err());
        assert!(merge(
            None,
            &parse_patch(None, None, Some("a,b,c,d"), None).expect("p")
        )
        .is_err());
    }

    #[test]
    fn cutoff_is_one_day_before_today_so_nothing_ends_early() {
        assert_eq!(super::days_from_civil("1970-01-01"), Some(0));
        assert_eq!(
            hive_core::workspace::civil_date(super::days_from_civil("2026-03-01").expect("d") - 1),
            "2026-02-28"
        );
    }

    #[test]
    fn one_time_instructions_need_an_end_date_and_relative_dates_warn() {
        assert!(check_time_words(&request("Skip the tests today only", None)).is_err());
        let ended = merge(
            None,
            &parse_patch(None, Some("2026-12-05"), None, None).expect("p"),
        )
        .expect("ok");
        assert_eq!(
            check_time_words(&request("Skip the tests today only", ended)).expect("dated"),
            None
        );
        assert!(check_time_words(&request("The demo is tomorrow", None))
            .expect("warn")
            .is_some());
        assert_eq!(
            check_time_words(&request("Use Pretendard for Korean text", None)).expect("plain"),
            None
        );
    }
}
