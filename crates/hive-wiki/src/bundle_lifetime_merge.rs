//! Merge of claims that differ only in lifetime metadata during a bundle import (OV170-231).

use crate::rag::{CanonicalClaim, ClaimLifetime};

/// Merge the incoming lifetime metadata of one claim into the destination claim.
///
/// Returns `None` when anything other than the lifetime differs: that is a real conflict.
/// The merge is one-directional and never brings a deprecated destination claim back.
pub(crate) fn merge_lifetime(
    existing: &CanonicalClaim,
    incoming: &CanonicalClaim,
) -> Option<CanonicalClaim> {
    let mut merged = incoming.clone();
    merged.lifetime.clone_from(&existing.lifetime);
    if merged != *existing {
        return None;
    }
    merged.lifetime = match (&existing.lifetime, &incoming.lifetime) {
        (Some(existing), Some(incoming)) => Some(merge_fields(existing, incoming)),
        (existing, incoming) => existing.clone().or_else(|| incoming.clone()),
    };
    Some(merged)
}

fn merge_fields(existing: &ClaimLifetime, incoming: &ClaimLifetime) -> ClaimLifetime {
    let keep = |existing: &Option<String>, incoming: &Option<String>| {
        existing.clone().or_else(|| incoming.clone())
    };
    ClaimLifetime {
        recorded_at: keep(&existing.recorded_at, &incoming.recorded_at),
        review_after: keep(&existing.review_after, &incoming.review_after),
        expires_at: keep(&existing.expires_at, &incoming.expires_at),
        // An unpinned claim stores no value, so the bundle's pin fills it like any absent field.
        pinned: existing.pinned || incoming.pinned,
        aliases: if existing.aliases.is_empty() {
            incoming.aliases.clone()
        } else {
            existing.aliases.clone()
        },
        // Hive writes this as UTC seconds (`...Z`), so text order is time order.
        reconfirmed_at: existing
            .reconfirmed_at
            .clone()
            .max(incoming.reconfirmed_at.clone()),
        deprecated: existing
            .deprecated
            .clone()
            .or_else(|| incoming.deprecated.clone()),
        // A bundle never removes "keep only on this computer".
        keep_here: existing.keep_here || incoming.keep_here,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rag::{
        claim_digest, AssertionStatus, ClaimDeprecation, ClaimKind, ClaimProvenance, RagVisibility,
        RememberSourceKind,
    };

    fn claim(fact: &str, lifetime: Option<ClaimLifetime>) -> CanonicalClaim {
        let claim_id = format!("claim-{}", "a".repeat(64));
        let mut claim = CanonicalClaim {
            locator: format!(".hive/knowledge/Claims/user-root/{claim_id}.md"),
            claim_id,
            claim_key: "tests.lifetime".to_owned(),
            collection_id: "user-root".to_owned(),
            document_id: None,
            kind: ClaimKind::Decision,
            status: AssertionStatus::UserStated,
            visibility: RagVisibility::Shared,
            normalized_fact: fact.to_owned(),
            subject: None,
            provenance: ClaimProvenance {
                source_kind: RememberSourceKind::UserStatement,
                summary: "lifetime merge fixture".to_owned(),
                locator: "request:lifetime".to_owned(),
                digest: hive_core::sha256_digest(b"lifetime"),
            },
            scan_metadata: None,
            revision: 1,
            sources: Vec::new(),
            supersedes: Vec::new(),
            replacement: None,
            observed_at: None,
            verified_at: None,
            digest: String::new(),
            lifetime,
        };
        claim.digest = claim_digest(&claim);
        claim
    }

    fn deprecated(at: &str, reason: &str) -> ClaimDeprecation {
        ClaimDeprecation {
            at: at.to_owned(),
            reason: reason.to_owned(),
            replaced_by: None,
        }
    }

    fn merged(
        existing: Option<ClaimLifetime>,
        incoming: Option<ClaimLifetime>,
    ) -> Option<ClaimLifetime> {
        merge_lifetime(
            &claim("Same fact.", existing),
            &claim("Same fact.", incoming),
        )
        .expect("only the lifetime differs")
        .lifetime
    }

    #[test]
    fn any_difference_outside_the_lifetime_is_not_merged() {
        let existing = claim("Same fact.", None);
        assert_eq!(
            merge_lifetime(&existing, &claim("Another fact.", None)),
            None
        );
        // The revision is outside the claim digest, so an equal digest alone is not enough.
        let mut revised = existing.clone();
        revised.revision = 2;
        assert_eq!(revised.digest, existing.digest);
        assert_eq!(merge_lifetime(&existing, &revised), None);
    }

    #[test]
    fn a_missing_lifetime_takes_the_other_side() {
        let lifetime = Some(ClaimLifetime {
            deprecated: Some(deprecated("2026-12-20T00:00:00Z", "moved")),
            ..ClaimLifetime::default()
        });
        assert_eq!(merged(None, lifetime.clone()), lifetime);
        assert_eq!(merged(lifetime.clone(), None), lifetime);
        assert_eq!(merged(None, None), None);
    }

    #[test]
    fn destination_values_win_and_only_absent_ones_are_filled() {
        let existing = ClaimLifetime {
            recorded_at: Some("2026-12-01T00:00:00Z".to_owned()),
            review_after: None,
            expires_at: Some("2027-01-01".to_owned()),
            pinned: true,
            aliases: vec!["here".to_owned()],
            reconfirmed_at: Some("2026-12-10T00:00:00Z".to_owned()),
            deprecated: Some(deprecated("2026-12-11T00:00:00Z", "here")),
            keep_here: false,
        };
        let incoming = ClaimLifetime {
            recorded_at: Some("2026-11-01T00:00:00Z".to_owned()),
            review_after: Some("2027-03-01".to_owned()),
            expires_at: Some("2027-02-01".to_owned()),
            pinned: false,
            aliases: vec!["there".to_owned()],
            reconfirmed_at: Some("2026-12-12T00:00:00Z".to_owned()),
            deprecated: Some(deprecated("2026-12-13T00:00:00Z", "there")),
            keep_here: false,
        };
        let expected = ClaimLifetime {
            review_after: incoming.review_after.clone(),
            reconfirmed_at: incoming.reconfirmed_at.clone(),
            ..existing.clone()
        };
        assert_eq!(
            merged(Some(existing.clone()), Some(incoming.clone())),
            Some(expected)
        );
        // An older confirmation from the bundle never replaces the newer one here.
        let kept = merged(Some(incoming.clone()), Some(existing)).expect("lifetime");
        assert_eq!(kept.reconfirmed_at, incoming.reconfirmed_at);
        assert_eq!(kept.deprecated, incoming.deprecated);
        assert!(kept.pinned);
    }

    #[test]
    fn a_mark_on_either_side_stays() {
        let marked = Some(ClaimLifetime {
            keep_here: true,
            ..ClaimLifetime::default()
        });
        let free = Some(ClaimLifetime {
            pinned: true,
            ..ClaimLifetime::default()
        });
        for (here, there) in [
            (&marked, &free),
            (&free, &marked),
            (&marked, &None),
            (&None, &marked),
        ] {
            let merged = merged(here.clone(), there.clone()).expect("lifetime");
            assert!(merged.keep_here);
        }
    }
}
