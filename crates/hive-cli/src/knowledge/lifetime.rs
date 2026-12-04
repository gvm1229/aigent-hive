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

fn recorded_at() -> String {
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

/// Build lifetime metadata from remember options; `None` when nothing is set.
pub(super) fn parse_lifetime(
    review_after: Option<&str>,
    expires_at: Option<&str>,
    aliases: Option<&str>,
    pinned: bool,
) -> Result<Option<ClaimLifetime>, WikiError> {
    let aliases = aliases
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|alias| !alias.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let lifetime = ClaimLifetime {
        recorded_at: None,
        review_after: review_after.map(str::to_owned),
        expires_at: expires_at.map(str::to_owned),
        pinned,
        aliases,
    };
    if lifetime.is_unused() {
        return Ok(None);
    }
    let lifetime = ClaimLifetime {
        recorded_at: Some(recorded_at()),
        ..lifetime
    };
    hive_wiki::rag::validate_lifetime(&lifetime)
        .map_err(|error| WikiError::InvalidInput(error.to_string()))?;
    Ok(Some(lifetime))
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
                && claim.status != AssertionStatus::Superseded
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
                && claim.status != AssertionStatus::Superseded
                && claim
                    .lifetime
                    .as_ref()
                    .is_some_and(|lifetime| lifetime.pinned)
        })
        .collect::<Vec<_>>();
    pinned.sort_by(|left, right| right.revision.cmp(&left.revision));
    pinned
        .into_iter()
        .take(MAX_PINNED_CLAIMS)
        .map(|claim| claim.normalized_fact.clone())
        .collect()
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
    let today = today();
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
    if let Some(object) = result.as_object_mut() {
        object.insert("lifetime_hits_dropped".to_owned(), Value::from(dropped));
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::{check_time_words, parse_lifetime};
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
    fn lifetime_options_validate_dates_aliases_and_stay_absent_when_unused() {
        assert_eq!(parse_lifetime(None, None, None, false).expect("none"), None);
        let lifetime = parse_lifetime(Some("2027-01-31"), None, Some("폰트, font"), true)
            .expect("ok")
            .expect("some");
        assert_eq!(lifetime.aliases, ["폰트", "font"]);
        assert!(lifetime.pinned);
        assert!(lifetime.recorded_at.is_some());
        assert!(parse_lifetime(Some("next month"), None, None, false).is_err());
        assert!(parse_lifetime(None, None, Some("a,b,c,d"), false).is_err());
        assert!(parse_lifetime(None, None, Some("a,A"), false).is_err());
    }

    #[test]
    fn one_time_instructions_need_an_end_date_and_relative_dates_warn() {
        assert!(check_time_words(&request("Skip the tests today only", None)).is_err());
        let ended = parse_lifetime(None, Some("2026-12-05"), None, false).expect("ok");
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
