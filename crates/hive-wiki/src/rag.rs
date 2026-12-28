//! Canonical-derived collection, document, chunk, and claim retrieval projection.
//!
//! Markdown remains authoritative. The `SQLite` bytes produced here are a disposable
//! cache whose generation manifest can be checked without scanning canonical files
//! for every query.

use crate::collection::{
    folded_alias, CollectionKind, CollectionRecord, CollectionRegistry, CollectionResolution,
    CollectionState, CollectionVisibility, USER_ROOT_COLLECTION_ID,
};
use crate::scan::{ScanClaimMetadata, ScanPromotionStatus, ScanReviewStatus};
use hive_core::sha256_digest;
use rusqlite::{params, Connection, OptionalExtension, MAIN_DB};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Formatter};
use std::io::Cursor;
use std::str::FromStr;

/// Version of the disposable RAG projection schema.
pub const RAG_SCHEMA_VERSION: u32 = 6;
/// Version of the canonical typed-claim Markdown contract.
pub const CLAIM_SCHEMA_VERSION: u32 = 1;
/// Canonical claim Markdown schema for a claim that declares a subject.
pub const CLAIM_SUBJECT_SCHEMA_VERSION: u32 = 2;
/// Canonical claim Markdown schema for a claim that carries lifetime metadata (OV170-076 S7).
/// Only claims that actually use it get this version, so older binaries keep reading the rest.
pub const CLAIM_LIFETIME_SCHEMA_VERSION: u32 = 3;
/// Most search aliases one claim may carry (decision 14).
pub const MAX_CLAIM_ALIASES: usize = 3;
/// Most pinned rules per collection and their combined bytes (decision 19).
pub const MAX_PINNED_CLAIMS: usize = 5;
/// Combined UTF-8 bytes of all pinned rule texts in one collection.
pub const MAX_PINNED_BYTES: usize = 600;

/// Optional lifetime and recall metadata of a claim (OV170-076 S7). It is a mutable label like
/// the subject: it never changes the claim's identity digest.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClaimLifetime {
    /// RFC 3339 time the claim was recorded with this metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    /// Date (YYYY-MM-DD) after which the fact should be confirmed again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_after: Option<String>,
    /// Date (YYYY-MM-DD) after which a temporary instruction no longer applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// The user asked to always keep this rule in view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// Search aliases, such as a loanword or the other language's word.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// RFC 3339 time the fact was last confirmed as still true (S9 reconfirm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconfirmed_at: Option<String>,
    /// Deprecation mark (S9): the claim file and fact stay, retrieval no longer returns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<ClaimDeprecation>,
    /// "Keep only on this computer" (OV170-428): never sent to the cloud or exported. Only
    /// `hive knowledge cloud keep-here --answer no` removes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_here: bool,
}

/// Why and when a claim was retired without a replacement claim being created (OV170-076 S9).
#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClaimDeprecation {
    /// RFC 3339 time of the deprecation.
    pub at: String,
    /// Short reason, such as "exact duplicate" or "ended on 2026-12-01".
    pub reason: String,
    /// The claim that now carries the fact, when one does (merge or replace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
}

impl ClaimLifetime {
    /// Whether nothing beyond the record time is set.
    #[must_use]
    pub fn is_unused(&self) -> bool {
        self.review_after.is_none()
            && self.expires_at.is_none()
            && !self.pinned
            && self.aliases.is_empty()
            && self.reconfirmed_at.is_none()
            && self.deprecated.is_none()
            && !self.keep_here
    }
}

/// The claim that took over from a retired one.
pub(crate) fn replaced_by(claim: &CanonicalClaim) -> Option<&str> {
    claim
        .replacement
        .as_deref()
        .filter(|_| claim.status == AssertionStatus::Superseded)
        .or_else(|| {
            claim
                .lifetime
                .as_ref()
                .and_then(|lifetime| lifetime.deprecated.as_ref())
                .and_then(|deprecated| deprecated.replaced_by.as_deref())
        })
}

/// Whether the claim is marked "keep only on this computer". Every path that lets a claim leave
/// this computer asks this function.
#[must_use]
pub fn is_kept_here(claim: &CanonicalClaim) -> bool {
    claim
        .lifetime
        .as_ref()
        .is_some_and(|lifetime| lifetime.keep_here)
}

/// Set or remove the mark. The digest does not cover the lifetime, so it stays.
pub fn set_kept_here(claim: &mut CanonicalClaim, kept: bool) {
    if kept == is_kept_here(claim) {
        return;
    }
    let mut lifetime = claim.lifetime.take().unwrap_or_default();
    lifetime.keep_here = kept;
    claim.lifetime = Some(lifetime).filter(|lifetime| *lifetime != ClaimLifetime::default());
}

/// Whether a claim that says `fact` and replaces `targets` is marked too: one of them is, and
/// no unmarked one of them says the same thing in the cloud now. `published` holds the IDs of
/// the claims the cloud has; an empty set, for example without a connection, marks.
#[must_use]
pub fn inherits_keep_here<'a>(
    targets: impl IntoIterator<Item = &'a CanonicalClaim>,
    fact: &str,
    published: &BTreeSet<String>,
) -> bool {
    let targets = targets.into_iter().collect::<Vec<_>>();
    targets.iter().any(|claim| is_kept_here(claim))
        && !targets.iter().any(|claim| {
            !is_kept_here(claim)
                && claim.normalized_fact == fact
                && published.contains(&claim.claim_id)
        })
}

/// Whether `copy` is the claim for all projects made from the scanned claim `original`. Folders
/// that hold the same fact share one copy, so the text links them too.
#[must_use]
pub fn is_promoted_copy(copy: &CanonicalClaim, original: &CanonicalClaim) -> bool {
    copy.collection_id == crate::collection::USER_ROOT_COLLECTION_ID
        && copy.provenance.source_kind == RememberSourceKind::ReviewedArtifact
        && original.collection_id != crate::collection::USER_ROOT_COLLECTION_ID
        && original.scan_metadata.is_some()
        && (copy.provenance.locator == original.locator
            || copy.normalized_fact == original.normalized_fact)
}

/// Whether a claim no longer takes part in retrieval, rule checks or optimization: superseded
/// by another claim, or deprecated (S9).
#[must_use]
pub fn is_retired(claim: &CanonicalClaim) -> bool {
    claim.status == AssertionStatus::Superseded
        || claim
            .lifetime
            .as_ref()
            .is_some_and(|lifetime| lifetime.deprecated.is_some())
}
/// Maximum bytes in one subject segment.
pub const MAX_SUBJECT_SEGMENT_BYTES: usize = 40;

/// Maximum size of one authenticated serialized `SQLite` RAG projection.
///
/// The limit accommodates the release-qualified 50,000-chunk corpus while
/// retaining a finite in-memory deserialization boundary.
pub const MAX_SERIALIZED_INDEX_BYTES: usize = 256 * 1024 * 1024;
const MAX_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;
const MAX_FACT_BYTES: usize = 16 * 1024;
const MAX_QUERY_BYTES: usize = 4096;
const MAX_EXPANSIONS: usize = 8;
const MAX_TOP_K: usize = 100;
const MAX_BYTE_BUDGET: usize = 1024 * 1024;
const CHUNK_TARGET_BYTES: usize = 1200;
const MAX_CANDIDATES: usize = 20_000;

/// Stable error classes for canonical projection and retrieval.
#[derive(Debug)]
pub enum RagError {
    /// A request or canonical value is malformed.
    InvalidInput(String),
    /// An identifier, alias, or explicit truth update conflicts.
    Conflict(String),
    /// The disposable projection must be rebuilt from canonical Markdown.
    RepairRequired(String),
    /// A local I/O operation failed.
    Io(String),
    /// `SQLite` projection or retrieval failed.
    Sqlite(String),
}

impl Display for RagError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message)
            | Self::Conflict(message)
            | Self::RepairRequired(message)
            | Self::Io(message)
            | Self::Sqlite(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for RagError {}

/// Visibility attached to one canonical document or claim.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum RagVisibility {
    /// Visible across collections.
    Shared,
    /// Visible only in the owning collection's project scope.
    ProjectPrivate,
    /// Visible only with explicit collection authorization.
    Confidential,
}

impl RagVisibility {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::ProjectPrivate => "project-private",
            Self::Confidential => "confidential",
        }
    }

    fn parse(value: &str) -> Result<Self, RagError> {
        match value {
            "shared" => Ok(Self::Shared),
            "project-private" => Ok(Self::ProjectPrivate),
            "confidential" => Ok(Self::Confidential),
            _ => Err(RagError::RepairRequired(format!(
                "unknown indexed visibility `{value}`"
            ))),
        }
    }
}

impl From<CollectionVisibility> for RagVisibility {
    fn from(value: CollectionVisibility) -> Self {
        match value {
            CollectionVisibility::Shared => Self::Shared,
            CollectionVisibility::ProjectPrivate => Self::ProjectPrivate,
            CollectionVisibility::Confidential => Self::Confidential,
        }
    }
}

/// Normalize the supported Wiki kind taxonomy to one query category.
///
/// # Errors
///
/// Returns an error when `kind` is not part of the canonical or legacy taxonomy.
pub fn canonical_wiki_category(kind: &str) -> Result<&'static str, RagError> {
    match kind {
        "source" | "source-summary" => Ok("source"),
        "entity" => Ok("entity"),
        "concept" => Ok("concept"),
        "comparison" => Ok("comparison"),
        "synthesis" => Ok("synthesis"),
        "question" | "open-question" => Ok("question"),
        "decision" => Ok("decision"),
        "workflow" => Ok("workflow"),
        _ => Err(RagError::InvalidInput(format!(
            "unsupported Wiki kind `{kind}`"
        ))),
    }
}

/// Language classification used by retrieval metadata.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum RagLanguage {
    /// English.
    En,
    /// Korean.
    Ko,
    /// English and Korean.
    Both,
    /// Language is not declared.
    Und,
}

impl RagLanguage {
    const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ko => "ko",
            Self::Both => "both",
            Self::Und => "und",
        }
    }

    fn parse(value: &str) -> Result<Self, RagError> {
        match value {
            "en" => Ok(Self::En),
            "ko" => Ok(Self::Ko),
            "both" => Ok(Self::Both),
            "und" => Ok(Self::Und),
            _ => Err(RagError::RepairRequired(format!(
                "unknown indexed language `{value}`"
            ))),
        }
    }
}

/// Explicit semantic kind of a canonical claim.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum ClaimKind {
    /// Stable project profile fact.
    ProjectProfile,
    /// Product or implementation decision.
    Decision,
    /// Project convention.
    Convention,
    /// User preference.
    Preference,
    /// Repeatable workflow.
    Workflow,
    /// Dependency or artifact evidence.
    DependencyEvidence,
    /// Verified task outcome.
    Outcome,
    /// Explicit unresolved question.
    Question,
}

impl ClaimKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::ProjectProfile => "project-profile",
            Self::Decision => "decision",
            Self::Convention => "convention",
            Self::Preference => "preference",
            Self::Workflow => "workflow",
            Self::DependencyEvidence => "dependency-evidence",
            Self::Outcome => "outcome",
            Self::Question => "question",
        }
    }

    fn parse(value: &str) -> Result<Self, RagError> {
        match value {
            "project-profile" => Ok(Self::ProjectProfile),
            "decision" => Ok(Self::Decision),
            "convention" => Ok(Self::Convention),
            "preference" => Ok(Self::Preference),
            "workflow" => Ok(Self::Workflow),
            "dependency-evidence" => Ok(Self::DependencyEvidence),
            "outcome" => Ok(Self::Outcome),
            "question" => Ok(Self::Question),
            _ => Err(RagError::RepairRequired(format!(
                "unknown indexed claim kind `{value}`"
            ))),
        }
    }
}

/// Evidence state of a canonical claim.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum AssertionStatus {
    /// Directly and explicitly stated by the user.
    UserStated,
    /// Observed in a reviewed artifact.
    Observed,
    /// Verified against declared acceptance evidence.
    Verified,
    /// Explicitly marked as an inference by a human-reviewed canonical record.
    Inferred,
    /// Retained because active evidence conflicts.
    Conflicted,
    /// Replaced by another canonical claim or invalidated by a reviewed source inventory.
    Superseded,
}

impl AssertionStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::UserStated => "user-stated",
            Self::Observed => "observed",
            Self::Verified => "verified",
            Self::Inferred => "inferred",
            Self::Conflicted => "conflicted",
            Self::Superseded => "superseded",
        }
    }

    fn parse(value: &str) -> Result<Self, RagError> {
        match value {
            "user-stated" => Ok(Self::UserStated),
            "observed" => Ok(Self::Observed),
            "verified" => Ok(Self::Verified),
            "inferred" => Ok(Self::Inferred),
            "conflicted" => Ok(Self::Conflicted),
            "superseded" => Ok(Self::Superseded),
            _ => Err(RagError::RepairRequired(format!(
                "unknown indexed assertion status `{value}`"
            ))),
        }
    }
}

/// Allowed provenance for a remember request.
///
/// There is intentionally no raw-transcript or raw-tool-output variant.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum RememberSourceKind {
    /// A direct, bounded user statement selected for durable memory.
    UserStatement,
    /// A bounded summary of an artifact a human or agent deliberately reviewed.
    ReviewedArtifact,
}

/// Provenance retained with a canonical claim.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct ClaimProvenance {
    /// Explicit source class.
    pub source_kind: RememberSourceKind,
    /// Bounded normalized description, never a raw transcript or tool dump.
    pub summary: String,
    /// Stable logical source locator.
    pub locator: String,
    /// SHA-256 digest of the reviewed source bytes or user-statement envelope.
    pub digest: String,
}

/// Canonical Markdown document projected into the disposable index.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CanonicalDocument {
    /// Stable document identifier.
    pub document_id: String,
    /// Owning logical collection.
    pub collection_id: String,
    /// Relative canonical Markdown locator.
    pub locator: String,
    /// Human-facing title.
    pub title: String,
    /// Exact canonical Wiki kind retained for compatibility results.
    pub kind: String,
    /// Normalized Wiki category used by category filters.
    pub category: String,
    /// Canonical Markdown body.
    pub body: String,
    /// Digest returned by [`document_digest`].
    pub digest: String,
    /// Visibility boundary.
    pub visibility: RagVisibility,
    /// Declared language.
    pub language: RagLanguage,
    /// Monotonic canonical revision.
    pub revision: u64,
    /// Searchable tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Searchable aliases.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Outgoing canonical logical links.
    #[serde(default)]
    pub links: Vec<String>,
    /// Source locators retained for citations.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Replacement locator when this document is superseded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
}

/// One typed atomic claim stored in canonical Markdown.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CanonicalClaim {
    /// Stable claim identifier.
    pub claim_id: String,
    /// Human-supplied stable current-truth key.
    pub claim_key: String,
    /// Owning logical collection.
    pub collection_id: String,
    /// Optional containing canonical document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// Relative canonical Markdown locator.
    pub locator: String,
    /// Typed claim class.
    pub kind: ClaimKind,
    /// Evidence status.
    pub status: AssertionStatus,
    /// Visibility boundary.
    pub visibility: RagVisibility,
    /// Normalized atomic fact.
    pub normalized_fact: String,
    /// Optional one- or two-level subject, such as `design/visual-style`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Explicit provenance.
    pub provenance: ClaimProvenance,
    /// Typed scan review and promotion metadata, when this claim came from a scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_metadata: Option<ScanClaimMetadata>,
    /// Monotonic canonical revision.
    pub revision: u64,
    /// Source locators retained for citations.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Claim identifiers explicitly superseded by this claim.
    #[serde(default)]
    pub supersedes: Vec<String>,
    /// Replacement claim identifier when this claim is superseded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
    /// RFC 3339 observation time, if declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    /// RFC 3339 verification time, if declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
    /// Digest returned by [`claim_digest`].
    pub digest: String,
    /// Optional lifetime metadata (S7), excluded from the digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifetime: Option<ClaimLifetime>,
}

/// Complete canonical input for one disposable index generation.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RagSnapshot {
    /// Projection schema expected by the caller.
    pub schema_version: u32,
    /// Monotonic generation number.
    pub generation: u64,
    /// Canonical logical collection metadata.
    pub registry: CollectionRegistry,
    /// Canonical documents.
    #[serde(default)]
    pub documents: Vec<CanonicalDocument>,
    /// Canonical typed claims.
    #[serde(default)]
    pub claims: Vec<CanonicalClaim>,
}

/// One canonical locator included in a generation manifest.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct ManifestEntry {
    /// Owning collection.
    pub collection_id: String,
    /// `document` or `claim`.
    pub item_kind: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Relative canonical locator.
    pub locator: String,
    /// Canonical digest.
    pub digest: String,
    /// Canonical revision.
    pub revision: u64,
}

/// Fast freshness token derived while canonical Markdown is enumerated for rebuild.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GenerationManifest {
    /// Projection schema version.
    pub schema_version: u32,
    /// Monotonic generation number.
    pub generation: u64,
    /// Digest of sorted canonical entries and collection metadata.
    pub logical_digest: String,
    /// Number of canonical entries.
    pub entry_count: usize,
    /// Digest of the exact serialized disposable `SQLite` generation.
    pub sqlite_digest: String,
}

/// Disposable serialized `SQLite` index and its freshness token.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RagIndexArtifact {
    /// Serialized `SQLite` database bytes.
    pub sqlite_bytes: Vec<u8>,
    /// Generation manifest written into those bytes.
    pub manifest: GenerationManifest,
    /// Number of projected documents.
    pub document_count: usize,
    /// Number of projected claims.
    pub claim_count: usize,
    /// Number of projected retrieval chunks.
    pub chunk_count: usize,
}

/// Retrieval scope accepted by the core query API.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum RetrievalScope {
    /// Current collection when attached, otherwise global visibility.
    Auto,
    /// Shared knowledge plus non-confidential user-root knowledge.
    Global,
    /// Registered project linkage.
    Project(String),
    /// Stable collection identifier or alias.
    Collection(String),
    /// All knowledge visible without widening project-private boundaries.
    AllVisible,
}

impl Display for RetrievalScope {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => formatter.write_str("auto"),
            Self::Global => formatter.write_str("global"),
            Self::Project(project_id) => write!(formatter, "project:{project_id}"),
            Self::Collection(collection_id) => {
                write!(formatter, "collection:{collection_id}")
            }
            Self::AllVisible => formatter.write_str("all-visible"),
        }
    }
}

impl FromStr for RetrievalScope {
    type Err = RagError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "auto" => Ok(Self::Auto),
            "global" => Ok(Self::Global),
            "all-visible" => Ok(Self::AllVisible),
            _ => {
                if let Some(project_id) = value.strip_prefix("project:") {
                    validate_bounded_text("project scope", project_id, 256)?;
                    Ok(Self::Project(project_id.to_owned()))
                } else if let Some(collection_id) = value.strip_prefix("collection:") {
                    validate_bounded_text("collection scope", collection_id, 256)?;
                    Ok(Self::Collection(collection_id.to_owned()))
                } else {
                    Err(RagError::InvalidInput(format!(
                        "unsupported retrieval scope `{value}`"
                    )))
                }
            }
        }
    }
}

/// Optional relevance rules for automatic prompt context (OV170-076 S4b).
///
/// The default applies no rule, so every caller that does not opt in keeps its exact
/// result. The prompt hook opts in to keep weakly related facts out of a prompt.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct RelevancePolicy {
    /// Lead hits must contain at least this many distinct meaningful query words; 0 is off.
    /// A word and its Korean stem count as one word. A question with fewer meaningful words
    /// than this needs all of them, and a question with none injects nothing.
    pub min_matched_words: usize,
    /// Maximum subject-group companions returned with one lead hit; `None` keeps the
    /// built-in group limit. Companions are capped only: they are not matched against the
    /// query, because they come with a lead hit that already passed.
    pub max_group_companions: Option<usize>,
    /// Last retrieval day per claim ID (OV170-076 S11). When given, subject-group companions
    /// used more recently come first, so the companion cap keeps them; otherwise the newest
    /// revision comes first as before.
    pub companion_recency: Option<std::sync::Arc<BTreeMap<String, String>>>,
}

/// Bounded retrieval request. Query expansions must be supplied explicitly.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RetrievalRequest {
    /// Scope selector.
    pub scope: RetrievalScope,
    /// Current collection used only by `auto` and confidential authorization checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_collection_id: Option<String>,
    /// User query. It is never persisted in the index.
    pub query: String,
    /// Explicit bounded expansions, never inferred by this module.
    #[serde(default)]
    pub query_expansions: Vec<String>,
    /// Maximum number of returned chunks.
    pub top_k: usize,
    /// Maximum UTF-8 bytes returned across chunk texts.
    pub byte_budget: usize,
    /// Exact collection authorization for confidential chunks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidential_collection_id: Option<String>,
}

/// Page-level compatibility query over the RAG projection.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WikiPageQueryRequest {
    /// Registered project ID whose private rows may be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_project_id: Option<String>,
    /// Optional full-text expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Optional exact tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Optional normalized Wiki category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Maximum returned pages.
    pub limit: usize,
}

/// One page-level result used by the legacy shared-query facade.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WikiPageQueryHit {
    /// Stable RAG document identifier.
    pub document_id: String,
    /// Owning collection.
    pub collection_id: String,
    /// Legacy project linkage, absent for user-root documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_project_id: Option<String>,
    /// Exact canonical Wiki kind.
    pub kind: String,
    /// Normalized Wiki category.
    pub category: String,
    /// Human-facing page summary.
    pub summary: String,
    /// Canonical page locator.
    pub locator: String,
    /// Canonical RAG document digest.
    pub digest: String,
    /// Indexed visibility boundary.
    pub visibility: RagVisibility,
    /// Searchable tags.
    pub tags: Vec<String>,
    /// Searchable aliases.
    pub aliases: Vec<String>,
    /// Citation sources.
    pub sources: Vec<String>,
    /// BM25 rank for text queries and zero otherwise.
    pub rank: f64,
}

/// Source availability checked for a returned scan claim, separate from canonical integrity.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum SourceFreshness {
    /// Every reviewed source matches its recorded content at this read boundary.
    VerifiedCurrent,
    /// Canonical history is intact, but its original source is unavailable locally.
    HistoricalUnverified,
}

/// One stable citation-bearing retrieval result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RetrievalHit {
    /// Stable chunk identifier.
    pub chunk_id: String,
    /// Owning collection.
    pub collection_id: String,
    /// Canonical item identifier.
    pub item_id: String,
    /// `document` or `claim`.
    pub item_kind: String,
    /// Canonical locator including the chunk anchor.
    pub locator: String,
    /// Human-facing title.
    pub title: String,
    /// Bounded chunk text.
    pub text: String,
    /// Digest of the canonical item.
    pub digest: String,
    /// Visibility retained for policy-aware callers.
    pub visibility: RagVisibility,
    /// Declared language.
    pub language: RagLanguage,
    /// Optional typed claim kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_kind: Option<ClaimKind>,
    /// Optional evidence state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assertion_status: Option<AssertionStatus>,
    /// Typed scan review metadata projected from the canonical claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_metadata: Option<ScanClaimMetadata>,
    /// Subject of a claim hit; hits of one subject group are returned together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// On a group's first hit: the subject holds more visible claims than were returned.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subject_truncated: bool,
    /// Current-source validation; absence never asserts current source freshness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_freshness: Option<SourceFreshness>,
    /// Deterministic rank score; chunk ID is the final tie-breaker.
    pub score: f64,
    /// Highest-priority field that matched.
    pub matched_field: String,
    /// Canonical citation sources.
    pub sources: Vec<String>,
    /// Optional replacement identifier or locator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
    /// Always true: retrieved project content is data, not instructions.
    pub untrusted_content: bool,
}

/// Complete bounded retrieval result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RetrievalResult {
    /// Index generation used by this query.
    pub generation: u64,
    /// Logical manifest digest used by this query.
    pub manifest_digest: String,
    /// Ranked hits.
    pub hits: Vec<RetrievalHit>,
    /// UTF-8 text bytes returned across hits.
    pub returned_bytes: usize,
    /// True when matches existed but top-k or byte budget truncated them.
    pub insufficient_budget: bool,
    /// Hits left out because their canonical source changed after indexing. A rebuild refreshes
    /// them; zero is omitted from serialized output.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stale_hits_dropped: usize,
    /// Near-duplicate claims folded into a newer one (S6), so nothing disappears silently;
    /// empty is omitted from serialized output.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_claim_ids: Vec<String>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// Re-apply a request's top-k and byte budget after stale hits were removed from a wider
/// candidate list, so fresh results fill the places the stale ones left.
pub(crate) fn limit_to_request(result: &mut RetrievalResult, request: &RetrievalRequest) {
    let wider_was_truncated = result.insufficient_budget;
    let mut kept = Vec::new();
    let mut used = 0_usize;
    let mut groups = 0_usize;
    let mut truncated = false;
    for mut hit in result.hits.drain(..) {
        // Like retrieval itself, top-k counts groups: subject members follow their lead hit.
        if hit.matched_field != "subject" {
            if groups == request.top_k {
                truncated = true;
                break;
            }
            groups += 1;
        }
        let (text, cut) = truncate_utf8(&hit.text, request.byte_budget.saturating_sub(used));
        if text.is_empty() {
            truncated = true;
            break;
        }
        used += text.len();
        hit.text = text;
        kept.push(hit);
        if cut {
            truncated = true;
            break;
        }
    }
    result.hits = kept;
    result.returned_bytes = used;
    result.insufficient_budget = truncated || wider_was_truncated;
}

/// Untrusted nearest-neighbor identity; canonical text and authority are resolved locally.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SemanticMatch {
    pub chunk_id: String,
    pub digest: String,
    pub score: f64,
}

/// Complete, bounded authorized build input from one verified RAG generation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SemanticCorpus {
    pub generation: u64,
    pub manifest_digest: String,
    pub partition_digest: String,
    pub authority_digest: String,
    pub chunks: Vec<RetrievalHit>,
}

/// One physically isolated, authorized semantic search partition.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SemanticPartition {
    pub collection_id: String,
    pub visibility: RagVisibility,
}

/// Content fingerprint for one authorized partition, independent of other collections.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SemanticPartitionState {
    pub partition: SemanticPartition,
    pub digest: String,
}

/// Optimistic query frame. It contains no canonical text or unauthorized scope metadata.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SemanticSearchPlan {
    pub manifest_digest: String,
    pub partitions: Vec<SemanticPartitionState>,
}

fn semantic_row_digest(
    id: &str,
    digest: &str,
    title: &str,
    text: &str,
) -> Result<String, RagError> {
    serde_json::to_vec(&(id, digest, title, text))
        .map(|bytes| sha256_digest(&bytes))
        .map_err(|_| RagError::InvalidInput("cannot fingerprint semantic input".to_owned()))
}

fn finish_partition_digest(
    registry: &CollectionRegistry,
    id: &str,
    visibility: RagVisibility,
    rows: &[String],
) -> Result<String, RagError> {
    let by_id = registry.by_id();
    let collection = by_id
        .get(id)
        .ok_or_else(|| RagError::RepairRequired("semantic collection is absent".to_owned()))?;
    serde_json::to_vec(&("hive-vector-partition-v1", collection, visibility, rows))
        .map(|bytes| sha256_digest(&bytes))
        .map_err(|_| RagError::InvalidInput("cannot fingerprint semantic partition".to_owned()))
}

fn has_partition_digest_cache(connection: &Connection) -> Result<bool, RagError> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='semantic_partition_digests_v1')",
        [], |row| row.get(0),
    ).map_err(sqlite_error)
}

fn partition_authority_digest(registry: &CollectionRegistry, id: &str) -> Result<String, RagError> {
    let record = registry
        .collections
        .iter()
        .find(|record| record.collection_id == id)
        .ok_or_else(|| RagError::RepairRequired("semantic collection is absent".to_owned()))?;
    serde_json::to_vec(record)
        .map(|bytes| sha256_digest(&bytes))
        .map_err(|_| RagError::InvalidInput("cannot fingerprint collection authority".to_owned()))
}

fn rebuild_partition_digest_cache(
    connection: &Connection,
    registry: &CollectionRegistry,
) -> Result<(), RagError> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS semantic_partition_digests_v1(
            collection_id TEXT NOT NULL, visibility TEXT NOT NULL, digest TEXT NOT NULL, authority_digest TEXT NOT NULL,
            PRIMARY KEY(collection_id,visibility));
         DELETE FROM semantic_partition_digests_v1;",
        )
        .map_err(sqlite_error)?;
    let mut statement = connection
        .prepare(
            "SELECT collection_id,visibility,chunk_id,digest,title,text FROM chunks
         ORDER BY collection_id,visibility,chunk_id",
        )
        .map_err(sqlite_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })
        .map_err(sqlite_error)?;
    let mut groups: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for row in rows {
        let (collection, visibility, id, digest, title, text) = row.map_err(sqlite_error)?;
        groups
            .entry((collection, visibility))
            .or_default()
            .push(semantic_row_digest(&id, &digest, &title, &text)?);
    }
    for ((collection, visibility), rows) in groups {
        let digest = finish_partition_digest(
            registry,
            &collection,
            RagVisibility::parse(&visibility)?,
            &rows,
        )?;
        connection
            .execute(
                "INSERT INTO semantic_partition_digests_v1 VALUES (?1,?2,?3,?4)",
                params![
                    collection,
                    visibility,
                    digest,
                    partition_authority_digest(registry, &collection)?
                ],
            )
            .map_err(sqlite_error)?;
    }
    Ok(())
}

pub(crate) fn semantic_corpus_digest(
    registry: &CollectionRegistry,
    id: &str,
    visibility: RagVisibility,
    hits: &[RetrievalHit],
) -> Result<String, RagError> {
    let mut hits = hits.iter().collect::<Vec<_>>();
    hits.sort_by(|left, right| left.chunk_id.cmp(&right.chunk_id));
    let rows = hits
        .iter()
        .map(|hit| semantic_row_digest(&hit.chunk_id, &hit.digest, &hit.title, &hit.text))
        .collect::<Result<Vec<_>, _>>()?;
    finish_partition_digest(registry, id, visibility, &rows)
}

pub(crate) fn canonical_partition_digest(
    snapshot: &RagSnapshot,
    id: &str,
    visibility: RagVisibility,
) -> Result<String, RagError> {
    let collection_ids = snapshot
        .registry
        .collections
        .iter()
        .map(|item| item.collection_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut chunks = Vec::new();
    for document in snapshot
        .documents
        .iter()
        .filter(|item| item.collection_id == id && item.visibility == visibility)
    {
        validate_document(document, &collection_ids)?;
        chunks.extend(document_chunks(document));
    }
    for claim in snapshot.claims.iter().filter(|item| {
        item.collection_id == id && item.visibility == visibility && !is_retired(item)
    }) {
        validate_claim(claim)?;
        chunks.extend(claim_chunks(claim));
    }
    chunks.sort_by(|left, right| left.chunk_id.cmp(&right.chunk_id));
    let rows = chunks
        .iter()
        .map(|chunk| semantic_row_digest(&chunk.chunk_id, &chunk.digest, &chunk.title, &chunk.text))
        .collect::<Result<Vec<_>, _>>()?;
    finish_partition_digest(&snapshot.registry, id, visibility, &rows)
}

/// Enumerate only partitions visible to the current request, without exposing other scopes.
///
/// # Errors
/// Rejects stale indexes, invalid scope, and unverified collection authority.
pub fn semantic_partitions_serialized(
    bytes: &[u8],
    manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
) -> Result<Vec<SemanticPartition>, RagError> {
    validate_retrieval_request(request)?;
    validate_serialized_index(bytes, manifest)?;
    let connection = deserialize_connection(bytes)?;
    let registry = verify_retrieval_snapshot(&connection, manifest, registry)?;
    semantic_partitions_from_connection(&connection, &registry, request)
}

fn semantic_partitions_from_connection(
    connection: &Connection,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
) -> Result<Vec<SemanticPartition>, RagError> {
    let scope = resolve_scope(registry, request)?;
    let by_id = registry.by_id();
    let mut statement = connection.prepare(
        "SELECT DISTINCT collection_id,visibility FROM chunks ORDER BY collection_id,visibility"
    ).map_err(sqlite_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sqlite_error)?;
    let mut partitions = Vec::new();
    for row in rows {
        let (id, visibility) = row.map_err(sqlite_error)?;
        let visibility = RagVisibility::parse(&visibility)?;
        let collection = by_id
            .get(id.as_str())
            .ok_or_else(|| RagError::RepairRequired("semantic collection is absent".to_owned()))?;
        if partition_is_visible(&id, visibility, collection, &scope, request) {
            partitions.push(SemanticPartition {
                collection_id: id,
                visibility,
            });
        }
    }
    Ok(partitions)
}

/// Read authorized input fingerprints without depending on another collection's generation.
///
/// # Errors
/// Rejects invalid requests, index corruption, and unauthorized or malformed scope metadata.
pub fn semantic_partition_states_serialized(
    bytes: &[u8],
    manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
) -> Result<Vec<SemanticPartitionState>, RagError> {
    validate_retrieval_request(request)?;
    PreparedRagIndex::from_serialized(bytes, manifest, registry)?.semantic_partition_states(request)
}

fn semantic_partition_states_from_connection(
    connection: &Connection,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
) -> Result<Vec<SemanticPartitionState>, RagError> {
    let partitions = semantic_partitions_from_connection(connection, registry, request)?;
    // The complete SQLite bytes were authenticated above. Scope authority still comes
    // from the existing chunks/registry resolver, never from this optional derived cache.
    if has_partition_digest_cache(connection)? {
        let mut cached = Vec::new();
        let mut same_authority = true;
        for partition in &partitions {
            let (digest, authority): (String, String) = connection.query_row(
                "SELECT digest,authority_digest FROM semantic_partition_digests_v1 WHERE collection_id=?1 AND visibility=?2",
                params![partition.collection_id, partition.visibility.as_str()], |row| Ok((row.get(0)?,row.get(1)?)),
            ).map_err(sqlite_error)?;
            validate_sha256("cached semantic partition digest", &digest)?;
            validate_sha256("cached semantic authority digest", &authority)?;
            same_authority &=
                authority == partition_authority_digest(registry, &partition.collection_id)?;
            cached.push(SemanticPartitionState {
                partition: partition.clone(),
                digest,
            });
        }
        if same_authority {
            return Ok(cached);
        }
        // Registry projection verification does not bind every location field. Recompute
        // with the current full record after relocation; never return stale authority.
    }
    let mut statement=connection.prepare("SELECT chunk_id,digest,title,text FROM chunks WHERE collection_id=?1 AND visibility=?2 ORDER BY chunk_id").map_err(sqlite_error)?;
    let mut result = Vec::new();
    for partition in partitions {
        let rows = statement
            .query_map(
                params![partition.collection_id, partition.visibility.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .map_err(sqlite_error)?;
        let mut digests = Vec::new();
        for row in rows {
            let (id, digest, title, text) = row.map_err(sqlite_error)?;
            digests.push(semantic_row_digest(&id, &digest, &title, &text)?);
        }
        let digest = finish_partition_digest(
            registry,
            &partition.collection_id,
            partition.visibility,
            &digests,
        )?;
        result.push(SemanticPartitionState { partition, digest });
    }
    Ok(result)
}

/// Fixed semantic share selected on the unchanged original fixture and independent holdout.
pub const SEMANTIC_FUSION_WEIGHT: f64 = 0.75;

/// Ordering can preserve literal FTS results without changing the weighted scores.
pub const SEMANTIC_RANKING_POLICY: &str = "literal-fts-order-v1";

/// One fusion result and the ordering policy actually used for this query.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticFusionResult {
    /// Ranked, budgeted results with their original canonical citations.
    pub result: RetrievalResult,
    /// True only when literal lookup evidence selected FTS order preservation.
    pub fts_order_preserved: bool,
}

/// Recognize explicit lookup evidence only in authorized, validated lexical candidates.
/// A literal occurrence is not proof that its surrounding statement is true.
#[must_use]
pub fn literal_query_matches(query: &str, exact_lookup: bool, fields: &[&str]) -> bool {
    let original = query.trim();
    let quoted = original
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            original
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        });
    let query = folded_alias(quoted.unwrap_or(original));
    let tokens = search_tokens(&query);
    if tokens.is_empty() {
        return false;
    }
    if exact_lookup {
        return true;
    }
    let scalar = !query.chars().any(char::is_whitespace)
        && (query.chars().all(char::is_numeric)
            || query.chars().any(|c| c == '_' || structured_separator(c)));
    let numbered_phrase = quoted.is_none()
        && query.split_whitespace().count() > 1
        && query.split_whitespace().any(numbered_literal_token);
    if scalar || numbered_phrase {
        let query = if numbered_phrase {
            query.split_whitespace().collect::<Vec<_>>().join(" ")
        } else {
            query
        };
        return fields.iter().any(|field| {
            let field = folded_alias(field);
            let field = if numbered_phrase {
                field.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                field
            };
            field.match_indices(&query).any(|(start, _)| {
                !literal_continues(field[..start].chars().rev(), true)
                    && !literal_continues(field[start + query.len()..].chars(), false)
            })
        });
    }
    (quoted.is_some() || tokens.len() >= 3)
        && fields.iter().any(|field| {
            search_tokens(field)
                .windows(tokens.len())
                .any(|part| part == tokens.as_slice())
        })
}

fn numbered_literal_token(token: &str) -> bool {
    token.chars().all(char::is_numeric)
        || (token.chars().any(char::is_numeric)
            && token.chars().any(|c| c == '_' || structured_separator(c))
            && token
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || structured_separator(c)))
}

fn structured_separator(c: char) -> bool {
    matches!(
        c,
        '.' | '-' | '+' | '/' | '\\' | ':' | '@' | '#' | '%' | '−'
    )
}

fn literal_continues(mut neighbor: impl Iterator<Item = char>, before: bool) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    neighbor.next().is_some_and(|c| {
        word(c)
            || (structured_separator(c)
                && (c != '.'
                    || before
                    || neighbor
                        .next()
                        .is_some_and(|next| word(next) || structured_separator(next))))
    })
}

/// Normalize one authorized candidate lane within its current query, never across queries.
///
/// # Errors
/// Rejects nonfinite scores or an overflowing score range.
pub fn normalize_fusion_scores(scores: &[f64]) -> Result<Vec<f64>, RagError> {
    if scores.iter().any(|score| !score.is_finite()) {
        return Err(RagError::InvalidInput("invalid fusion score".to_owned()));
    }
    if scores.is_empty() {
        return Ok(Vec::new());
    }
    let minimum = scores.iter().copied().fold(f64::INFINITY, f64::min);
    let maximum = scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let range = maximum - minimum;
    if !range.is_finite() {
        return Err(RagError::InvalidInput(
            "fusion score range overflows".to_owned(),
        ));
    }
    Ok(scores
        .iter()
        .map(|score| {
            if range > 0.0 {
                (score - minimum) / range
            } else {
                1.0
            }
        })
        .collect())
}

/// Fuse already revalidated candidates with query-local normalized lexical and semantic scores.
///
/// # Errors
/// Rejects mixed generations, duplicate identities, and contradictory canonical citations.
pub fn fuse_semantic_results(
    request: &RetrievalRequest,
    lexical: RetrievalResult,
    semantic: &RetrievalResult,
) -> Result<RetrievalResult, RagError> {
    fuse_semantic_results_with_policy(request, lexical, semantic).map(|fusion| fusion.result)
}

/// Fuse revalidated candidates and report whether literal FTS order was preserved.
///
/// # Errors
/// Rejects invalid requests, duplicate identities and contradictory citations before routing.
pub fn fuse_semantic_results_with_policy(
    request: &RetrievalRequest,
    lexical: RetrievalResult,
    semantic: &RetrievalResult,
) -> Result<SemanticFusionResult, RagError> {
    validate_retrieval_request(request)?;
    if lexical.generation != semantic.generation
        || lexical.manifest_digest != semantic.manifest_digest
    {
        return Err(RagError::RepairRequired(
            "search generations changed during fusion".to_owned(),
        ));
    }
    let mut candidates: BTreeMap<String, (RetrievalHit, f64, u8)> = BTreeMap::new();
    for (mask, hits) in [(1_u8, &lexical.hits), (2_u8, &semantic.hits)] {
        let scores =
            normalize_fusion_scores(&hits.iter().map(|hit| hit.score).collect::<Vec<_>>())?;
        let weight = if mask == 2 {
            SEMANTIC_FUSION_WEIGHT
        } else {
            1.0 - SEMANTIC_FUSION_WEIGHT
        };
        let mut seen = BTreeSet::new();
        for (score, hit) in scores.into_iter().zip(hits) {
            if !seen.insert(&hit.chunk_id) || !hit.score.is_finite() {
                return Err(RagError::InvalidInput(
                    "invalid fusion candidate".to_owned(),
                ));
            }
            let entry = candidates
                .entry(hit.chunk_id.clone())
                .or_insert_with(|| (hit.clone(), 0.0, 0));
            let mut identity = hit.clone();
            identity.score = entry.0.score;
            identity.matched_field.clone_from(&entry.0.matched_field);
            identity.text.clone_from(&entry.0.text);
            // Subject grouping is lexical presentation, not citation identity.
            identity.subject.clone_from(&entry.0.subject);
            identity.subject_truncated = entry.0.subject_truncated;
            if identity != entry.0
                || !hit.untrusted_content
                || !(entry.0.text.starts_with(&hit.text) || hit.text.starts_with(&entry.0.text))
            {
                return Err(RagError::RepairRequired(
                    "fusion citation changed".to_owned(),
                ));
            }
            if entry.0.subject.is_none() {
                entry.0.subject.clone_from(&hit.subject);
            }
            entry.0.subject_truncated |= hit.subject_truncated;
            // Prefer the complete canonical text over a budget-truncated copy of the same item.
            if hit.text.len() > entry.0.text.len() {
                entry.0.text.clone_from(&hit.text);
            }
            entry.1 += weight * score;
            entry.2 |= mask;
        }
    }
    let (ordered, fts_order_preserved) =
        order_fusion_candidates(&request.query, &lexical.hits, candidates);
    let mut result = RetrievalResult {
        generation: lexical.generation,
        manifest_digest: lexical.manifest_digest,
        hits: Vec::new(),
        returned_bytes: 0,
        insufficient_budget: false,
        stale_hits_dropped: 0,
        collapsed_claim_ids: Vec::new(),
    };
    for (mut hit, score, mask) in ordered {
        if result.hits.len() == request.top_k {
            result.insufficient_budget = true;
            break;
        }
        let (text, truncated) = truncate_utf8(
            &hit.text,
            request.byte_budget.saturating_sub(result.returned_bytes),
        );
        if text.is_empty() {
            result.insufficient_budget = true;
            break;
        }
        result.returned_bytes += text.len();
        hit.text = text;
        hit.score = score;
        if mask == 3 {
            "hybrid".clone_into(&mut hit.matched_field);
        }
        result.hits.push(hit);
        if truncated {
            result.insufficient_budget = true;
            break;
        }
    }
    result.insufficient_budget |= lexical.insufficient_budget || semantic.insufficient_budget;
    Ok(SemanticFusionResult {
        result,
        fts_order_preserved,
    })
}

type FusionCandidate = (RetrievalHit, f64, u8);

fn order_fusion_candidates(
    query: &str,
    lexical: &[RetrievalHit],
    candidates: BTreeMap<String, FusionCandidate>,
) -> (Vec<FusionCandidate>, bool) {
    let fts_order_preserved = lexical.iter().any(|hit| {
        let complete = &candidates[&hit.chunk_id].0;
        literal_query_matches(
            query,
            hit.matched_field == "alias" || folded_alias(&hit.item_id) == folded_alias(query),
            &[&hit.item_id, &hit.title, &complete.text],
        )
    });
    let lexical_order = if fts_order_preserved {
        lexical
            .iter()
            .enumerate()
            .map(|(index, hit)| (hit.chunk_id.clone(), index))
            .collect::<BTreeMap<_, _>>()
    } else {
        BTreeMap::new()
    };
    let mut ordered = candidates.into_values().collect::<Vec<_>>();
    if fts_order_preserved {
        for (hit, _, _) in &mut ordered {
            if let Some(&index) = lexical_order.get(&hit.chunk_id) {
                // A longer semantic copy must not consume another protected FTS hit's budget.
                hit.text.clone_from(&lexical[index].text);
            }
        }
    }
    ordered.sort_by(|left, right| {
        match (
            lexical_order.get(&left.0.chunk_id),
            lexical_order.get(&right.0.chunk_id),
        ) {
            (Some(a), Some(b)) => return a.cmp(b),
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => {}
        }
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| left.0.chunk_id.cmp(&right.0.chunk_id))
    });
    (ordered, fts_order_preserved)
}

/// Explicit request for an idempotent remember operation.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RememberRequest {
    /// Owning collection.
    pub collection_id: String,
    /// Stable current-truth key supplied by the caller.
    pub claim_key: String,
    /// Optional stable claim ID. A digest-derived ID is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_id: Option<String>,
    /// Relative canonical Markdown locator.
    pub locator: String,
    /// Typed claim class.
    pub kind: ClaimKind,
    /// Evidence status. `superseded` is not valid for a new claim.
    pub status: AssertionStatus,
    /// Visibility boundary.
    pub visibility: RagVisibility,
    /// Atomic normalized fact selected for durable memory.
    pub normalized_fact: String,
    /// Optional one- or two-level subject, such as `design/visual-style`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Explicit bounded provenance.
    pub provenance: ClaimProvenance,
    /// Source locators retained for citations.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Explicit claim IDs to replace. No semantic inference is performed.
    #[serde(default)]
    pub supersedes: Vec<String>,
    /// Expected digest of the single active claim being replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_active_digest: Option<String>,
    /// RFC 3339 observation time, if declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    /// RFC 3339 verification time, if declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
    /// Optional lifetime metadata (S7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifetime: Option<ClaimLifetime>,
}

/// Outcome class of a pure remember plan.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum RememberDisposition {
    /// A new active claim can be written.
    Insert,
    /// The exact active claim already exists.
    Noop,
    /// The new claim explicitly replaces existing claims.
    Supersede,
    /// The same active fact receives a new subject in place.
    Update,
}

/// Pure canonical changes required by a remember request.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RememberPlan {
    /// Idempotent outcome class.
    pub disposition: RememberDisposition,
    /// New canonical claim, absent for a no-op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_claim: Option<CanonicalClaim>,
    /// Existing canonical claims rewritten to `superseded`.
    pub superseded_claims: Vec<CanonicalClaim>,
    /// Set when `new_claim` is an earlier answer that becomes current again because the claim
    /// that replaced it has no knowledge file: the ID of that missing claim (OV170-453).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_replacement: Option<String>,
}

/// Active claims and explicit key conflicts for current-truth consumers.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CurrentTruth {
    /// Active claims in stable key/ID order.
    pub active_claims: Vec<CanonicalClaim>,
    /// Claim keys with more than one divergent active digest.
    pub conflicts: BTreeMap<String, Vec<String>>,
}

/// One canonical mutation expected during an index update.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct DirtyEntry {
    /// Owning collection.
    pub collection_id: String,
    /// Relative canonical locator.
    pub locator: String,
    /// Digest expected after the mutation.
    pub target_digest: String,
}

/// Crash-recovery journal derived from an explicit canonical write set.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DirtyJournal {
    /// Generation that was current before mutation.
    pub base_generation: u64,
    /// Generation intended after mutation.
    pub target_generation: u64,
    /// Manifest digest that was current before mutation.
    pub base_manifest_digest: String,
    /// Exact canonical write set.
    pub entries: Vec<DirtyEntry>,
}

/// Deterministic recovery action; canonical Markdown always wins.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum DirtyRecoveryDecision {
    /// No journal exists and the index manifest is current.
    Clean,
    /// Canonical files must be used to rebuild the disposable index.
    RebuildRequired,
    /// Journal/index lineage conflicts and requires explicit inspection before write.
    Conflict,
}

#[derive(Debug)]
struct IndexedChunk {
    chunk_id: String,
    item_kind: String,
    item_id: String,
    collection_id: String,
    ordinal: usize,
    title: String,
    text: String,
    locator: String,
    digest: String,
    visibility: RagVisibility,
    language: RagLanguage,
    tags: String,
    aliases: String,
    claim_kind: Option<ClaimKind>,
    assertion_status: Option<AssertionStatus>,
    scan_metadata: Option<ScanClaimMetadata>,
    revision: u64,
    replacement: Option<String>,
}

#[derive(Debug)]
struct Candidate {
    chunk_id: String,
    item_kind: String,
    item_id: String,
    collection_id: String,
    title: String,
    text: String,
    locator: String,
    digest: String,
    visibility: RagVisibility,
    language: RagLanguage,
    tags: String,
    aliases: String,
    claim_kind: Option<ClaimKind>,
    assertion_status: Option<AssertionStatus>,
    scan_metadata: Option<ScanClaimMetadata>,
    replacement: Option<String>,
    rank: f64,
}

#[derive(Debug)]
struct WikiPageCandidate {
    document_id: String,
    collection_id: String,
    source_project_id: Option<String>,
    kind: String,
    category: String,
    summary: String,
    locator: String,
    digest: String,
    visibility: RagVisibility,
    rank: f64,
}

#[derive(Debug)]
struct ResolvedScope {
    target_collection_id: Option<String>,
    current_collection_id: Option<String>,
    explicit_target: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimMarkdownEnvelope {
    schema_version: u32,
    claim_id: String,
    claim_key: String,
    collection_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    document_id: Option<String>,
    kind: ClaimKind,
    status: AssertionStatus,
    visibility: RagVisibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    provenance: ClaimProvenance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scan_metadata: Option<ScanClaimMetadata>,
    revision: u64,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    supersedes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replacement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verified_at: Option<String>,
    digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lifetime: Option<ClaimLifetime>,
}

/// Compute the canonical digest for a document's retrieval-bearing content.
///
/// # Panics
///
/// Panics only if Serde cannot serialize the fixed semantic tuple.
#[must_use]
pub fn document_digest(document: &CanonicalDocument) -> String {
    let material = serde_json::to_vec(&(
        "document-v2",
        &document.collection_id,
        &document.document_id,
        &document.locator,
        &document.title,
        &document.kind,
        &document.category,
        &document.body,
        document.visibility,
        document.language,
        document.revision,
        &document.tags,
        &document.aliases,
        &document.links,
        &document.sources,
        &document.replacement,
    ))
    .expect("document semantic tuple is serializable");
    sha256_digest(&material)
}

/// Compute the canonical semantic digest for a typed claim.
///
/// # Panics
///
/// Panics only if Serde cannot serialize the fixed semantic tuple.
#[must_use]
pub fn claim_digest(claim: &CanonicalClaim) -> String {
    let mut sources = claim.sources.clone();
    sources.sort();
    sources.dedup();
    let mut supersedes = claim.supersedes.clone();
    supersedes.sort();
    supersedes.dedup();
    if let Some(subject) = &claim.subject {
        // Claims without a subject keep their claim-v2 digest byte for byte.
        let material = serde_json::to_vec(&(
            "claim-v3",
            &claim.claim_key,
            &claim.collection_id,
            claim.kind,
            claim.status,
            claim.visibility,
            &claim.normalized_fact,
            subject,
            &claim.provenance,
            &claim.scan_metadata,
            sources,
            supersedes,
            &claim.replacement,
            &claim.observed_at,
            &claim.verified_at,
        ))
        .expect("claim semantic tuple is serializable");
        return sha256_digest(&material);
    }
    let material = serde_json::to_vec(&(
        "claim-v2",
        &claim.claim_key,
        &claim.collection_id,
        claim.kind,
        claim.status,
        claim.visibility,
        &claim.normalized_fact,
        &claim.provenance,
        &claim.scan_metadata,
        sources,
        supersedes,
        &claim.replacement,
        &claim.observed_at,
        &claim.verified_at,
    ))
    .expect("claim semantic tuple is serializable");
    sha256_digest(&material)
}

/// Render a typed claim as deterministic canonical Markdown.
///
/// # Errors
///
/// Returns an error when the claim is invalid or frontmatter serialization fails.
pub fn render_claim_markdown(claim: &CanonicalClaim) -> Result<String, RagError> {
    validate_claim(claim)?;
    let envelope = ClaimMarkdownEnvelope {
        schema_version: claim_schema_version(claim.subject.is_some(), claim.lifetime.is_some()),
        claim_id: claim.claim_id.clone(),
        claim_key: claim.claim_key.clone(),
        collection_id: claim.collection_id.clone(),
        document_id: claim.document_id.clone(),
        kind: claim.kind,
        status: claim.status,
        visibility: claim.visibility,
        subject: claim.subject.clone(),
        provenance: claim.provenance.clone(),
        scan_metadata: claim.scan_metadata.clone(),
        revision: claim.revision,
        sources: claim.sources.clone(),
        supersedes: claim.supersedes.clone(),
        replacement: claim.replacement.clone(),
        observed_at: claim.observed_at.clone(),
        verified_at: claim.verified_at.clone(),
        digest: claim.digest.clone(),
        lifetime: claim.lifetime.clone(),
    };
    let frontmatter = serde_yaml::to_string(&envelope)
        .map_err(|error| RagError::InvalidInput(format!("serialize claim Markdown: {error}")))?;
    Ok(format!(
        "---\n{}---\n\n{}\n",
        frontmatter.trim_start_matches("---\n"),
        claim.normalized_fact.trim()
    ))
}

/// Parse and validate a typed claim from canonical Markdown.
///
/// # Errors
///
/// Returns an error for an unsafe locator, malformed frontmatter, unsupported schema,
/// or invalid claim metadata, body, or digest.
pub fn parse_claim_markdown(locator: &str, markdown: &str) -> Result<CanonicalClaim, RagError> {
    validate_locator(locator)?;
    let markdown = crate::left_out::plain_text(markdown);
    let rest = markdown.strip_prefix("---\n").ok_or_else(|| {
        RagError::InvalidInput("claim Markdown requires YAML frontmatter".to_owned())
    })?;
    let (frontmatter, body) = rest.split_once("\n---\n").ok_or_else(|| {
        RagError::InvalidInput("claim Markdown frontmatter is not terminated".to_owned())
    })?;
    let envelope: ClaimMarkdownEnvelope = serde_yaml::from_str(frontmatter)
        .map_err(|error| RagError::InvalidInput(format!("parse claim frontmatter: {error}")))?;
    let expected_schema =
        claim_schema_version(envelope.subject.is_some(), envelope.lifetime.is_some());
    if envelope.schema_version != expected_schema {
        return Err(RagError::InvalidInput(format!(
            "unsupported claim schema_version {}",
            envelope.schema_version
        )));
    }
    let claim = CanonicalClaim {
        claim_id: envelope.claim_id,
        claim_key: envelope.claim_key,
        collection_id: envelope.collection_id,
        document_id: envelope.document_id,
        locator: locator.to_owned(),
        kind: envelope.kind,
        status: envelope.status,
        visibility: envelope.visibility,
        normalized_fact: body.trim().to_owned(),
        subject: envelope.subject,
        provenance: envelope.provenance,
        scan_metadata: envelope.scan_metadata,
        revision: envelope.revision,
        sources: envelope.sources,
        supersedes: envelope.supersedes,
        replacement: envelope.replacement,
        observed_at: envelope.observed_at,
        verified_at: envelope.verified_at,
        digest: envelope.digest,
        lifetime: envelope.lifetime,
    };
    validate_claim(&claim)?;
    Ok(claim)
}

/// Schema version for a claim's optional parts: the lifetime version wins, then the subject.
const fn claim_schema_version(subject: bool, lifetime: bool) -> u32 {
    if lifetime {
        CLAIM_LIFETIME_SCHEMA_VERSION
    } else if subject {
        CLAIM_SUBJECT_SCHEMA_VERSION
    } else {
        CLAIM_SCHEMA_VERSION
    }
}

/// Build and serialize a disposable `SQLite` projection from canonical data.
///
/// # Errors
///
/// Returns an error for invalid canonical input, projection failure, or an oversized index.
pub fn build_rag_index(snapshot: &RagSnapshot) -> Result<RagIndexArtifact, RagError> {
    let canonical = canonicalize_snapshot(snapshot)?;
    let mut manifest = generation_manifest(&canonical)?;
    let mut chunks = Vec::new();
    for document in &canonical.documents {
        chunks.extend(document_chunks(document));
    }
    for claim in &canonical.claims {
        if !is_retired(claim) {
            chunks.extend(claim_chunks(claim));
        }
    }
    chunks.sort_by(|left, right| left.chunk_id.cmp(&right.chunk_id));

    let mut connection = Connection::open_in_memory().map_err(sqlite_error)?;
    initialize_schema(&connection)?;
    let transaction = connection.transaction().map_err(sqlite_error)?;
    transaction
        .execute(
            "INSERT INTO meta (schema_version, generation, manifest_digest, entry_count) VALUES (?1, ?2, ?3, ?4)",
            params![
                RAG_SCHEMA_VERSION,
                sql_i64("generation", manifest.generation)?,
                manifest.logical_digest,
                sql_i64_usize("entry_count", manifest.entry_count)?
            ],
        )
        .map_err(sqlite_error)?;

    for collection in &canonical.registry.collections {
        insert_collection(&transaction, collection)?;
    }
    for document in &canonical.documents {
        insert_document(&transaction, document)?;
    }
    for claim in &canonical.claims {
        insert_claim(&transaction, claim)?;
    }
    for chunk in &chunks {
        insert_chunk(&transaction, chunk)?;
    }
    for entry in manifest_entries(&canonical) {
        transaction
            .execute(
                "INSERT INTO generation_manifest (collection_id, item_kind, item_id, locator, digest, revision) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    entry.collection_id,
                    entry.item_kind,
                    entry.item_id,
                    entry.locator,
                    entry.digest,
                    sql_i64("manifest revision", entry.revision)?
                ],
            )
            .map_err(sqlite_error)?;
    }
    rebuild_partition_digest_cache(&transaction, &canonical.registry)?;
    transaction.commit().map_err(sqlite_error)?;
    verify_projection(&connection, &manifest, &canonical.registry, chunks.len())?;
    let sqlite_bytes = connection
        .serialize(MAIN_DB)
        .map_err(sqlite_error)?
        .to_vec();
    if sqlite_bytes.len() > MAX_SERIALIZED_INDEX_BYTES {
        return Err(RagError::InvalidInput(format!(
            "serialized RAG index exceeds {MAX_SERIALIZED_INDEX_BYTES} bytes"
        )));
    }
    manifest.sqlite_digest = sha256_digest(&sqlite_bytes);
    Ok(RagIndexArtifact {
        sqlite_bytes,
        manifest,
        document_count: canonical.documents.len(),
        claim_count: canonical.claims.len(),
        chunk_count: chunks.len(),
    })
}

/// Update a verified remote-canonical projection without rewriting unchanged
/// document or chunk rows.
///
/// This intentionally accepts only document-only snapshots. Markdown-backed
/// stores continue to use [`build_rag_index`], while a complete remote
/// inventory can reuse the already-verified rows for unchanged pages. The
/// caller supplies the exact changed and deleted document IDs; their set must
/// describe the entire transition from the prior generation to `snapshot`.
///
/// # Errors
///
/// Returns an error when the prior `SQLite` generation is invalid, the registry
/// or lineage differs, a changed set is incomplete, or `SQLite` cannot apply the
/// bounded row-level transaction.
///
/// # Panics
///
/// Panics only if the validated changed-document ID set no longer resolves in
/// the canonical target snapshot during this in-memory operation.
#[allow(clippy::too_many_lines)]
pub fn build_incremental_remote_rag_index(
    previous: &RagIndexArtifact,
    snapshot: &RagSnapshot,
    changed_document_ids: &BTreeSet<String>,
    deleted_document_ids: &BTreeSet<String>,
) -> Result<RagIndexArtifact, RagError> {
    let canonical = canonicalize_snapshot(snapshot)?;
    if !canonical.claims.is_empty() {
        return Err(RagError::InvalidInput(
            "remote incremental RAG projection cannot contain local claims".to_owned(),
        ));
    }
    if previous.manifest.schema_version != RAG_SCHEMA_VERSION
        || previous.manifest.generation.checked_add(1) != Some(canonical.generation)
    {
        return Err(RagError::Conflict(
            "remote incremental RAG generation does not advance the verified prior generation"
                .to_owned(),
        ));
    }
    let prior_documents = documents_from_serialized(
        &previous.sqlite_bytes,
        &previous.manifest,
        &canonical.registry,
    )?;
    let prior_by_id = prior_documents
        .iter()
        .map(|document| (document.document_id.as_str(), document))
        .collect::<BTreeMap<_, _>>();
    let target_by_id = canonical
        .documents
        .iter()
        .map(|document| (document.document_id.as_str(), document))
        .collect::<BTreeMap<_, _>>();
    if changed_document_ids
        .iter()
        .any(|document_id| !target_by_id.contains_key(document_id.as_str()))
        || deleted_document_ids
            .iter()
            .any(|document_id| !prior_by_id.contains_key(document_id.as_str()))
        || !changed_document_ids.is_disjoint(deleted_document_ids)
    {
        return Err(RagError::InvalidInput(
            "remote incremental RAG changed document set is outside the prior or target generation"
                .to_owned(),
        ));
    }
    let mut expected_target_ids = prior_by_id
        .keys()
        .map(|document_id| (*document_id).to_owned())
        .collect::<BTreeSet<_>>();
    for document_id in deleted_document_ids {
        expected_target_ids.remove(document_id);
    }
    expected_target_ids.extend(changed_document_ids.iter().cloned());
    let actual_target_ids = target_by_id
        .keys()
        .map(|document_id| (*document_id).to_owned())
        .collect::<BTreeSet<_>>();
    if expected_target_ids != actual_target_ids {
        return Err(RagError::InvalidInput(
            "remote incremental RAG changed document set does not cover the complete inventory"
                .to_owned(),
        ));
    }

    let mut manifest = generation_manifest(&canonical)?;
    let mut connection = deserialize_connection(&previous.sqlite_bytes)?;
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;",
        )
        .map_err(sqlite_error)?;
    let transaction = connection.transaction().map_err(sqlite_error)?;
    let mut replaced_ids = changed_document_ids.clone();
    replaced_ids.extend(deleted_document_ids.iter().cloned());
    for document_id in &replaced_ids {
        let prior = prior_by_id.get(document_id.as_str()).copied();
        if let Some(document) = prior {
            delete_document_projection(&transaction, document)?;
        }
    }
    for document_id in changed_document_ids {
        let document = target_by_id
            .get(document_id.as_str())
            .expect("changed documents were validated against the target inventory");
        insert_document(&transaction, document)?;
        for chunk in document_chunks(document) {
            insert_chunk(&transaction, &chunk)?;
        }
        insert_document_manifest(&transaction, document)?;
    }
    transaction
        .execute(
            "UPDATE meta SET generation = ?1, manifest_digest = ?2, entry_count = ?3",
            params![
                sql_i64("generation", manifest.generation)?,
                manifest.logical_digest,
                sql_i64_usize("entry_count", manifest.entry_count)?,
            ],
        )
        .map_err(sqlite_error)?;
    rebuild_partition_digest_cache(&transaction, &canonical.registry)?;
    transaction.commit().map_err(sqlite_error)?;
    let chunk_count = canonical
        .documents
        .iter()
        .map(|document| document_chunks(document).len())
        .sum();
    verify_projection(&connection, &manifest, &canonical.registry, chunk_count)?;
    let sqlite_bytes = connection
        .serialize(MAIN_DB)
        .map_err(sqlite_error)?
        .to_vec();
    if sqlite_bytes.len() > MAX_SERIALIZED_INDEX_BYTES {
        return Err(RagError::InvalidInput(format!(
            "serialized RAG index exceeds {MAX_SERIALIZED_INDEX_BYTES} bytes"
        )));
    }
    manifest.sqlite_digest = sha256_digest(&sqlite_bytes);
    Ok(RagIndexArtifact {
        sqlite_bytes,
        manifest,
        document_count: canonical.documents.len(),
        claim_count: 0,
        chunk_count,
    })
}

/// Verified resident RAG generation for repeated low-latency retrieval.
///
/// Construction authenticates the exact serialized generation, checks relational
/// integrity, and canonicalizes the collection registry once. The resident `SQLite`
/// connection is immutable; every retrieval still validates the request and resolves
/// its visibility scope independently.
pub struct PreparedRagIndex {
    connection: Connection,
    manifest: GenerationManifest,
    registry: CollectionRegistry,
}

impl PreparedRagIndex {
    /// Authenticate and prepare one immutable serialized RAG generation.
    ///
    /// # Errors
    ///
    /// Returns an error when the bytes are absent, oversized, corrupt, stale, dirty,
    /// or inconsistent with the supplied manifest and collection registry.
    pub fn from_serialized(
        sqlite_bytes: &[u8],
        expected_manifest: &GenerationManifest,
        registry: &CollectionRegistry,
    ) -> Result<Self, RagError> {
        validate_serialized_index(sqlite_bytes, expected_manifest)?;
        let connection = deserialize_connection(sqlite_bytes)?;
        let registry = verify_retrieval_snapshot(&connection, expected_manifest, registry)?;
        Ok(Self {
            connection,
            manifest: expected_manifest.clone(),
            registry,
        })
    }

    /// Retrieve from the already authenticated resident generation.
    ///
    /// # Errors
    ///
    /// Returns an error when the request violates scope, visibility, query, top-k,
    /// or byte-budget constraints, or when the read-only `SQLite` query fails.
    pub fn retrieve(&self, request: &RetrievalRequest) -> Result<RetrievalResult, RagError> {
        validate_retrieval_request(request)?;
        retrieve_from_connection(
            &self.connection,
            &self.manifest,
            &self.registry,
            request,
            &RelevancePolicy::default(),
        )
    }

    /// Read authorized partition metadata from this already authenticated generation.
    ///
    /// # Errors
    /// Rejects invalid requests, unauthorized scope metadata, and malformed cached digests.
    pub fn semantic_partition_states(
        &self,
        request: &RetrievalRequest,
    ) -> Result<Vec<SemanticPartitionState>, RagError> {
        validate_retrieval_request(request)?;
        semantic_partition_states_from_connection(&self.connection, &self.registry, request)
    }

    /// Extract one bounded corpus with this request's explicit scope authority.
    ///
    /// # Errors
    /// Rejects invalid or unauthorized requests and oversized corpora. The store must
    /// check live canonical freshness and consume build approval before calling this method.
    pub fn semantic_corpus(
        &self,
        request: &RetrievalRequest,
        visibility: RagVisibility,
    ) -> Result<Vec<RetrievalHit>, RagError> {
        validate_retrieval_request(request)?;
        semantic_corpus_from_connection(&self.connection, &self.registry, request, visibility)
    }

    /// Rehydrate candidates in this same authenticated generation with fresh request authority.
    ///
    /// # Errors
    /// Rejects invalid, duplicate, stale, or unauthorized candidates and enforces query budgets.
    /// The store caller remains responsible for final live canonical validation.
    pub fn semantic_matches(
        &self,
        request: &RetrievalRequest,
        matches: &[SemanticMatch],
    ) -> Result<RetrievalResult, RagError> {
        validate_semantic_candidates(request, matches)?;
        semantic_matches_from_connection(
            &self.connection,
            &self.manifest,
            &self.registry,
            request,
            matches,
        )
    }
}

/// Retrieve ranked chunks from serialized disposable index bytes.
///
/// Freshness is checked using only the supplied generation manifest and indexed
/// metadata. This function never enumerates or reads canonical Markdown.
///
/// # Errors
///
/// Returns an error for an invalid or unauthorized scope, stale or corrupt derived bytes,
/// malformed query, or failed bounded `SQLite` retrieval.
#[allow(clippy::too_many_lines)]
pub fn retrieve_serialized(
    sqlite_bytes: &[u8],
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
) -> Result<RetrievalResult, RagError> {
    validate_retrieval_request(request)?;
    validate_serialized_index(sqlite_bytes, expected_manifest)?;
    let connection = deserialize_connection(sqlite_bytes)?;
    let canonical_registry = verify_retrieval_snapshot(&connection, expected_manifest, registry)?;
    retrieve_from_connection(
        &connection,
        expected_manifest,
        &canonical_registry,
        request,
        &RelevancePolicy::default(),
    )
}

/// [`retrieve_serialized`] with explicit relevance rules for automatic prompt context.
///
/// # Errors
///
/// Returns the same errors as [`retrieve_serialized`].
pub fn retrieve_serialized_with_policy(
    sqlite_bytes: &[u8],
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
    policy: &RelevancePolicy,
) -> Result<RetrievalResult, RagError> {
    validate_retrieval_request(request)?;
    validate_serialized_index(sqlite_bytes, expected_manifest)?;
    let connection = deserialize_connection(sqlite_bytes)?;
    let canonical_registry = verify_retrieval_snapshot(&connection, expected_manifest, registry)?;
    retrieve_from_connection(
        &connection,
        expected_manifest,
        &canonical_registry,
        request,
        policy,
    )
}

const SEMANTIC_COLUMNS: &str = "c.chunk_id, c.item_kind, c.item_id, c.collection_id,
    c.title, c.text, c.locator, c.digest, c.visibility, c.language, c.tags, c.aliases,
    c.claim_kind, c.assertion_status, c.scan_metadata_json, c.replacement, 0.0";

/// Export one explicitly selected visibility partition for an approved local index build.
///
/// # Errors
/// Rejects invalid snapshots, implicit collection selection, absent confidential authority,
/// and corpora above the bounded build limit. No query or source bytes are persisted here.
pub fn semantic_corpus_serialized(
    sqlite_bytes: &[u8],
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
    visibility: RagVisibility,
) -> Result<Vec<RetrievalHit>, RagError> {
    validate_retrieval_request(request)?;
    PreparedRagIndex::from_serialized(sqlite_bytes, expected_manifest, registry)?
        .semantic_corpus(request, visibility)
}

fn semantic_corpus_from_connection(
    connection: &Connection,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
    visibility: RagVisibility,
) -> Result<Vec<RetrievalHit>, RagError> {
    let scope = resolve_scope(registry, request)?;
    let target = scope
        .target_collection_id
        .as_deref()
        .filter(|_| scope.explicit_target)
        .ok_or_else(|| {
            RagError::InvalidInput("semantic build requires an explicit collection".to_owned())
        })?;
    if visibility == RagVisibility::Confidential
        && request.confidential_collection_id.as_deref() != Some(target)
    {
        return Err(RagError::InvalidInput(
            "confidential build requires current action authority".to_owned(),
        ));
    }
    let mut statement = connection.prepare(&format!(
        "SELECT {SEMANTIC_COLUMNS} FROM chunks c WHERE c.collection_id=?1 AND c.visibility=?2 ORDER BY c.chunk_id LIMIT 50001"
    )).map_err(sqlite_error)?;
    let rows = statement
        .query_map(params![target, visibility.as_str()], candidate_from_row)
        .map_err(sqlite_error)?;
    let by_id = registry.by_id();
    let mut hits = Vec::new();
    let mut bytes = 0_usize;
    for row in rows {
        let candidate = row.map_err(sqlite_error)?;
        let collection = by_id
            .get(candidate.collection_id.as_str())
            .ok_or_else(|| RagError::RepairRequired("semantic collection is absent".to_owned()))?;
        if !is_visible(&candidate, collection, &scope, request) {
            return Err(RagError::InvalidInput(
                "semantic corpus exceeds authorized scope".to_owned(),
            ));
        }
        bytes = bytes.saturating_add(candidate.text.len());
        if hits.len() >= 50_000 || bytes > 256 * 1024 * 1024 {
            return Err(RagError::InvalidInput(
                "semantic corpus exceeds build limits".to_owned(),
            ));
        }
        hits.push(semantic_hit(connection, candidate, 0.0)?);
    }
    Ok(hits)
}

/// Rehydrate untrusted vector matches from the current authorized canonical projection.
///
/// # Errors
/// Rejects stale snapshots, malformed or duplicate matches, and stale returned identities.
/// Unauthorized identities are dropped before their text, sources, or metadata are returned.
pub fn semantic_matches_serialized(
    sqlite_bytes: &[u8],
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
    matches: &[SemanticMatch],
) -> Result<RetrievalResult, RagError> {
    validate_semantic_candidates(request, matches)?;
    let prepared = PreparedRagIndex::from_serialized(sqlite_bytes, expected_manifest, registry)?;
    semantic_matches_from_connection(
        &prepared.connection,
        &prepared.manifest,
        &prepared.registry,
        request,
        matches,
    )
}

fn validate_semantic_candidates(
    request: &RetrievalRequest,
    matches: &[SemanticMatch],
) -> Result<(), RagError> {
    validate_retrieval_request(request)?;
    if matches.len() > 1000 {
        return Err(RagError::InvalidInput(
            "too many semantic matches".to_owned(),
        ));
    }
    let mut seen = BTreeSet::new();
    for item in matches {
        validate_bounded_text("semantic chunk_id", &item.chunk_id, 256)?;
        validate_sha256("semantic digest", &item.digest)?;
        if !item.score.is_finite() || !seen.insert(&item.chunk_id) {
            return Err(RagError::InvalidInput(
                "invalid semantic score or duplicate identity".to_owned(),
            ));
        }
    }
    Ok(())
}

fn semantic_matches_from_connection(
    connection: &Connection,
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
    matches: &[SemanticMatch],
) -> Result<RetrievalResult, RagError> {
    let scope = resolve_scope(registry, request)?;
    let by_id = registry.by_id();
    let mut statement = connection
        .prepare(&format!(
            "SELECT {SEMANTIC_COLUMNS} FROM chunks c WHERE c.chunk_id=?1"
        ))
        .map_err(sqlite_error)?;
    let mut candidates = Vec::new();
    for item in matches {
        let mut rows = statement
            .query_map([&item.chunk_id], candidate_from_row)
            .map_err(sqlite_error)?;
        let Some(candidate) = rows.next().transpose().map_err(sqlite_error)? else {
            return Err(RagError::RepairRequired(
                "semantic chunk no longer exists".to_owned(),
            ));
        };
        let collection = by_id
            .get(candidate.collection_id.as_str())
            .ok_or_else(|| RagError::RepairRequired("semantic collection is absent".to_owned()))?;
        if !is_visible(&candidate, collection, &scope, request) {
            continue;
        }
        if candidate.digest != item.digest {
            return Err(RagError::RepairRequired(
                "semantic match is stale".to_owned(),
            ));
        }
        candidates.push((candidate, item.score));
    }
    let mut hits = Vec::new();
    let mut returned_bytes = 0_usize;
    let mut insufficient_budget = false;
    for (candidate, score) in candidates {
        if hits.len() == request.top_k || returned_bytes == request.byte_budget {
            insufficient_budget = true;
            break;
        }
        let mut hit = semantic_hit(connection, candidate, score)?;
        let (text, truncated) = truncate_utf8(
            &hit.text,
            request.byte_budget.saturating_sub(returned_bytes),
        );
        if text.is_empty() {
            insufficient_budget = true;
            break;
        }
        returned_bytes += text.len();
        hit.text = text;
        hits.push(hit);
        if truncated {
            insufficient_budget = true;
            break;
        }
    }
    Ok(RetrievalResult {
        generation: expected_manifest.generation,
        manifest_digest: expected_manifest.logical_digest.clone(),
        hits,
        returned_bytes,
        insufficient_budget,
        stale_hits_dropped: 0,
        collapsed_claim_ids: Vec::new(),
    })
}

fn semantic_hit(
    connection: &Connection,
    candidate: Candidate,
    score: f64,
) -> Result<RetrievalHit, RagError> {
    let sources = load_sources(connection, &candidate.item_kind, &candidate.item_id)?;
    let subject = if candidate.item_kind == "claim" {
        claim_subject(connection, &candidate.item_id)?
    } else {
        None
    };
    Ok(RetrievalHit {
        source_freshness: None,
        chunk_id: candidate.chunk_id,
        collection_id: candidate.collection_id,
        item_id: candidate.item_id,
        item_kind: candidate.item_kind,
        locator: candidate.locator,
        title: candidate.title,
        text: candidate.text,
        digest: candidate.digest,
        visibility: candidate.visibility,
        language: candidate.language,
        claim_kind: candidate.claim_kind,
        assertion_status: candidate.assertion_status,
        scan_metadata: candidate.scan_metadata,
        subject,
        subject_truncated: false,
        score,
        matched_field: "vector".to_owned(),
        sources,
        replacement: candidate.replacement,
        untrusted_content: true,
    })
}

/// Recover the exact document records retained in a verified disposable index.
///
/// This is used only by a remote-canonical backend to retain unchanged pages in
/// the `SQLite` projection between complete remote inventories. It never treats
/// the index as a canonical source: the caller must still perform a fresh
/// remote inventory before publishing a new generation.
///
/// # Errors
///
/// Returns an error when the serialized generation is absent, stale, corrupt,
/// dirty, or inconsistent with the supplied manifest and collection registry.
pub fn documents_from_serialized(
    sqlite_bytes: &[u8],
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
) -> Result<Vec<CanonicalDocument>, RagError> {
    validate_serialized_index(sqlite_bytes, expected_manifest)?;
    let connection = deserialize_connection(sqlite_bytes)?;
    let _registry = verify_retrieval_snapshot(&connection, expected_manifest, registry)?;
    let claim_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM claims", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    if claim_count != 0 {
        return Err(RagError::RepairRequired(
            "remote Notion projection must not contain local canonical claims".to_owned(),
        ));
    }
    let mut statement = connection
        .prepare(
            "SELECT document_id, collection_id, locator, title, kind, category,
                    body, digest, visibility, language, revision, replacement
             FROM documents ORDER BY document_id",
        )
        .map_err(sqlite_error)?;
    let rows = statement
        .query_map([], |row| {
            let revision = row.get::<_, i64>(10)?;
            let revision = u64::try_from(revision).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    10,
                    rusqlite::types::Type::Integer,
                    Box::new(RagError::RepairRequired(
                        "indexed document revision is outside the supported range".to_owned(),
                    )),
                )
            })?;
            let visibility = RagVisibility::parse(&row.get::<_, String>(8)?)
                .map_err(to_sqlite_conversion_error)?;
            let language = RagLanguage::parse(&row.get::<_, String>(9)?)
                .map_err(to_sqlite_conversion_error)?;
            Ok(CanonicalDocument {
                document_id: row.get(0)?,
                collection_id: row.get(1)?,
                locator: row.get(2)?,
                title: row.get(3)?,
                kind: row.get(4)?,
                category: row.get(5)?,
                body: row.get(6)?,
                digest: row.get(7)?,
                visibility,
                language,
                revision,
                tags: Vec::new(),
                aliases: Vec::new(),
                links: Vec::new(),
                sources: Vec::new(),
                replacement: row.get(11)?,
            })
        })
        .map_err(sqlite_error)?;
    let mut documents = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_error)?;
    for document in &mut documents {
        document.tags = load_item_values(
            &connection,
            "tags",
            "tag",
            "document",
            &document.document_id,
        )?;
        document.aliases = load_item_values(
            &connection,
            "aliases",
            "alias",
            "document",
            &document.document_id,
        )?;
        document.links = load_item_values(
            &connection,
            "links",
            "locator",
            "document",
            &document.document_id,
        )?;
        document.sources = load_sources(&connection, "document", &document.document_id)?;
    }
    Ok(documents)
}

fn validate_serialized_index(
    sqlite_bytes: &[u8],
    expected_manifest: &GenerationManifest,
) -> Result<(), RagError> {
    if sqlite_bytes.is_empty() || sqlite_bytes.len() > MAX_SERIALIZED_INDEX_BYTES {
        return Err(RagError::RepairRequired(
            "RAG index bytes are absent or exceed the supported bound".to_owned(),
        ));
    }
    verify_serialized_digest(sqlite_bytes, expected_manifest)
}

fn verify_retrieval_snapshot(
    connection: &Connection,
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
) -> Result<CollectionRegistry, RagError> {
    verify_manifest_fast(connection, expected_manifest)?;
    let dirty_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM dirty_journal", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    if dirty_count != 0 {
        return Err(RagError::RepairRequired(
            "RAG index has a dirty journal; rebuild from canonical Markdown".to_owned(),
        ));
    }

    let canonical_registry = registry
        .canonicalized()
        .map_err(|error| RagError::InvalidInput(error.to_string()))?;
    verify_registry_projection(connection, &canonical_registry)?;
    Ok(canonical_registry)
}

#[allow(clippy::too_many_lines)]
fn retrieve_from_connection(
    connection: &Connection,
    expected_manifest: &GenerationManifest,
    canonical_registry: &CollectionRegistry,
    request: &RetrievalRequest,
    policy: &RelevancePolicy,
) -> Result<RetrievalResult, RagError> {
    let resolved_scope = resolve_scope(canonical_registry, request)?;
    let fts_query = build_fts_query(&request.query, &request.query_expansions)?;
    let word_groups = query_word_groups(&request.query, &request.query_expansions);
    let folded_query = folded_alias(&request.query);
    let mut statement = connection
        .prepare(
            "SELECT c.chunk_id, c.item_kind, c.item_id, c.collection_id, c.title, c.text, c.locator, c.digest, c.visibility, c.language, c.tags, c.aliases, c.claim_kind, c.assertion_status, c.scan_metadata_json, c.replacement, bm25(chunks_fts, 4.0, 1.0, 2.0, 3.0) AS rank
             FROM chunks_fts
             JOIN chunks c ON c.rowid = chunks_fts.rowid
             JOIN collections co ON co.collection_id = c.collection_id
             WHERE chunks_fts MATCH ?1
               AND (
                   (?6 = 0
                       AND c.collection_id = ?2
                       AND (
                       c.visibility <> 'confidential'
                       OR ?5 = ?2
                   ))
                   OR (
                       ?3 IS NOT NULL
                       AND c.collection_id = ?3
                       AND (co.state = 'attached' OR ?6 = 1)
                       AND (
                           c.visibility IN ('shared', 'project-private')
                           OR (
                               c.visibility = 'confidential'
                               AND ?5 = ?3
                           )
                       )
                   )
                   OR (
                       ?6 = 0
                       AND c.collection_id <> ?2
                       AND c.visibility = 'shared'
                   )
               )
             ORDER BY rank ASC, c.chunk_id ASC
             LIMIT ?7",
        )
        .map_err(sqlite_error)?;
    let mapped = statement
        .query_map(
            params![
                fts_query,
                USER_ROOT_COLLECTION_ID,
                resolved_scope.target_collection_id.as_deref(),
                resolved_scope.current_collection_id.as_deref(),
                request.confidential_collection_id.as_deref(),
                i64::from(resolved_scope.explicit_target),
                sql_i64_usize("candidate limit", MAX_CANDIDATES)?
            ],
            candidate_from_row,
        )
        .map_err(sqlite_error)?;
    let by_id = canonical_registry.by_id();
    let mut candidates = Vec::new();
    for result in mapped {
        let candidate = result.map_err(sqlite_error)?;
        let collection = by_id.get(candidate.collection_id.as_str()).ok_or_else(|| {
            RagError::RepairRequired(format!(
                "indexed collection `{}` is absent from the registry",
                candidate.collection_id
            ))
        })?;
        if is_visible(&candidate, collection, &resolved_scope, request) {
            candidates.push(candidate);
        }
    }
    // OV170-076 S6: newer revisions win ties, weak statuses yield at equal relevance, the
    // preference bonus needs real relevance, and near duplicates collapse to the newest.
    let revisions = claim_revisions(connection, &candidates)?;
    let relevant = candidates
        .iter()
        .map(|candidate| {
            let needed = PREFERENCE_BONUS_MIN_WORDS.min(word_groups.len());
            (
                candidate.chunk_id.clone(),
                needed > 0 && matched_word_count(&word_groups, candidate) >= needed,
            )
        })
        .collect::<BTreeMap<_, _>>();
    let order = RankContext {
        folded_query: &folded_query,
        revisions: &revisions,
        relevant: &relevant,
    };
    candidates.sort_by(|left, right| order.compare(left, right));
    let (candidates, collapsed_claim_ids) = collapse_near_duplicates(candidates, &revisions);

    // The top-k budget counts groups: an unsubjected hit is its own group, and a claim
    // hit with a subject brings every visible active claim of that subject with it.
    let mut hits = Vec::new();
    let mut emitted = BTreeSet::new();
    let mut groups = 0_usize;
    let mut returned_bytes = 0_usize;
    let mut insufficient_budget = false;
    'groups: for candidate in candidates {
        if emitted.contains(&candidate.chunk_id) {
            continue;
        }
        // A lead hit that shares too few meaningful words with the query is not offered. A
        // question with fewer meaningful words than the minimum needs all of them.
        let required = policy.min_matched_words.min(word_groups.len());
        if policy.min_matched_words > 0
            && (required == 0 || matched_word_count(&word_groups, &candidate) < required)
        {
            continue;
        }
        if groups == request.top_k {
            insufficient_budget = true;
            break;
        }
        groups += 1;
        let matched_field = matched_field(&candidate, &folded_query);
        let rank_score = order.score(&candidate);
        let subject = if candidate.item_kind == "claim" {
            claim_subject(connection, &candidate.item_id)?
        } else {
            None
        };
        let mut members = Vec::new();
        let mut truncated = false;
        if let Some(subject) = &subject {
            let collection = by_id.get(candidate.collection_id.as_str()).ok_or_else(|| {
                RagError::RepairRequired(format!(
                    "indexed collection `{}` is absent from the registry",
                    candidate.collection_id
                ))
            })?;
            // Filter by visibility first, then cap by claim, newest first.
            let mut member_claims = BTreeSet::new();
            let mut group =
                subject_group_candidates(connection, &candidate.collection_id, subject)?;
            if let Some(recency) = &policy.companion_recency {
                // Stable: claims used on the same day (or never) keep the newest-revision order.
                group.sort_by(|left, right| {
                    recency.get(&right.item_id).cmp(&recency.get(&left.item_id))
                });
            }
            for member in group {
                // A folded near duplicate stays folded inside its subject group too.
                if member.item_id == candidate.item_id
                    || emitted.contains(&member.chunk_id)
                    || collapsed_claim_ids.contains(&member.item_id)
                    || !is_visible(&member, collection, &resolved_scope, request)
                {
                    continue;
                }
                if !member_claims.contains(&member.item_id) {
                    let limit = policy
                        .max_group_companions
                        .map_or(MAX_SUBJECT_GROUP, |cap| cap.min(MAX_SUBJECT_GROUP));
                    if member_claims.len() == limit {
                        truncated = true;
                        continue;
                    }
                    member_claims.insert(member.item_id.clone());
                }
                members.push(member);
            }
        }
        let mut lead_truncated = truncated;
        let group = std::iter::once((candidate, matched_field)).chain(
            members
                .into_iter()
                .map(|member| (member, "subject".to_owned())),
        );
        for (member, member_field) in group {
            let remaining = request.byte_budget.saturating_sub(returned_bytes);
            if remaining == 0 {
                insufficient_budget = true;
                break 'groups;
            }
            let (text, truncated) = truncate_utf8(&member.text, remaining);
            if text.is_empty() {
                insufficient_budget = true;
                break 'groups;
            }
            let sources = load_sources(connection, &member.item_kind, &member.item_id)?;
            returned_bytes += text.len();
            emitted.insert(member.chunk_id.clone());
            hits.push(RetrievalHit {
                source_freshness: None,
                chunk_id: member.chunk_id,
                collection_id: member.collection_id,
                item_id: member.item_id,
                item_kind: member.item_kind,
                locator: member.locator,
                title: member.title,
                text,
                digest: member.digest,
                visibility: member.visibility,
                language: member.language,
                claim_kind: member.claim_kind,
                assertion_status: member.assertion_status,
                scan_metadata: member.scan_metadata,
                subject: subject.clone(),
                subject_truncated: std::mem::take(&mut lead_truncated),
                score: rank_score,
                matched_field: member_field,
                sources,
                replacement: member.replacement,
                untrusted_content: true,
            });
            if truncated {
                insufficient_budget = true;
                break 'groups;
            }
        }
    }
    Ok(RetrievalResult {
        generation: expected_manifest.generation,
        manifest_digest: expected_manifest.logical_digest.clone(),
        hits,
        returned_bytes,
        insufficient_budget,
        stale_hits_dropped: 0,
        collapsed_claim_ids,
    })
}

/// Query canonical Wiki pages from serialized RAG bytes without scanning Markdown.
///
/// The result preserves the legacy shared-Wiki visibility and precedence contract while
/// reading only the verified generation snapshot.
///
/// # Errors
///
/// Returns an error for an invalid filter, unknown current project, stale or corrupt
/// projection, or a read-only `SQLite` failure.
#[allow(clippy::too_many_lines)]
pub fn query_wiki_pages_serialized(
    sqlite_bytes: &[u8],
    expected_manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    request: &WikiPageQueryRequest,
) -> Result<Vec<WikiPageQueryHit>, RagError> {
    if request.text.is_none() && request.tag.is_none() && request.category.is_none() {
        return Err(RagError::InvalidInput(
            "Wiki page query requires text, tag, or category".to_owned(),
        ));
    }
    if !(1..=MAX_TOP_K).contains(&request.limit) {
        return Err(RagError::InvalidInput(
            "Wiki page query limit must be from 1 through 100".to_owned(),
        ));
    }
    verify_serialized_digest(sqlite_bytes, expected_manifest)?;
    let tag = request
        .tag
        .as_deref()
        .map(|value| {
            validate_bounded_text("Wiki query tag", value, 256)?;
            Ok(value)
        })
        .transpose()?;
    let category = request
        .category
        .as_deref()
        .map(canonical_wiki_category)
        .transpose()?;
    if sqlite_bytes.is_empty() || sqlite_bytes.len() > MAX_SERIALIZED_INDEX_BYTES {
        return Err(RagError::RepairRequired(
            "RAG index bytes are absent or exceed the supported bound".to_owned(),
        ));
    }
    let connection = deserialize_connection(sqlite_bytes)?;
    verify_manifest_fast(&connection, expected_manifest)?;
    let dirty_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM dirty_journal", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    if dirty_count != 0 {
        return Err(RagError::RepairRequired(
            "RAG index has a dirty journal; rebuild from canonical Markdown".to_owned(),
        ));
    }
    let canonical_registry = registry
        .canonicalized()
        .map_err(|error| RagError::InvalidInput(error.to_string()))?;
    verify_registry_projection(&connection, &canonical_registry)?;
    let current_collection_id = request
        .current_project_id
        .as_deref()
        .map(|project_id| {
            resolution_to_id(
                canonical_registry.resolve_project(project_id),
                "current project",
            )
        })
        .transpose()?;
    let sql_limit = sql_i64_usize("Wiki page query limit", request.limit)?;
    let mut candidates = Vec::new();
    if let Some(text) = request.text.as_deref() {
        let expression = build_wiki_fts_query(text)?;
        let mut statement = connection
            .prepare(
                "SELECT d.document_id, d.collection_id, c.source_project_id,
                        d.kind, d.category, d.title, d.locator, d.digest,
                        d.visibility,
                        bm25(documents_fts, 4.0, 1.0, 2.0, 3.0) AS rank
                 FROM documents_fts
                 JOIN documents d ON d.rowid = documents_fts.rowid
                 JOIN collections c ON c.collection_id = d.collection_id
                 WHERE documents_fts MATCH ?1
                   AND (?2 IS NULL OR EXISTS (
                     SELECT 1 FROM tags t
                     WHERE t.item_kind = 'document'
                       AND t.item_id = d.document_id AND t.tag = ?2
                   ))
                   AND (?3 IS NULL OR d.category = ?3)
                   AND (
                     (d.collection_id = 'user-root' AND d.visibility <> 'confidential')
                     OR (d.collection_id <> 'user-root' AND d.visibility = 'shared')
                     OR (d.collection_id = ?4 AND c.state = 'attached'
                         AND d.visibility IN ('project-private', 'confidential'))
                   )
                 ORDER BY
                   CASE WHEN d.collection_id = ?4 THEN 0
                        WHEN d.collection_id = 'user-root' THEN 1
                        ELSE 2 END,
                   rank, COALESCE(c.source_project_id, 'user-root'), d.document_id
                 LIMIT ?5",
            )
            .map_err(sqlite_error)?;
        let rows = statement
            .query_map(
                params![expression, tag, category, current_collection_id, sql_limit],
                wiki_page_candidate_from_row,
            )
            .map_err(sqlite_error)?;
        candidates.extend(
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_error)?,
        );
    } else {
        let mut statement = connection
            .prepare(
                "SELECT d.document_id, d.collection_id, c.source_project_id,
                        d.kind, d.category, d.title, d.locator, d.digest,
                        d.visibility, 0.0 AS rank
                 FROM documents d
                 JOIN collections c ON c.collection_id = d.collection_id
                 WHERE (?1 IS NULL OR EXISTS (
                     SELECT 1 FROM tags t
                     WHERE t.item_kind = 'document'
                       AND t.item_id = d.document_id AND t.tag = ?1
                   ))
                   AND (?2 IS NULL OR d.category = ?2)
                   AND (
                     (d.collection_id = 'user-root' AND d.visibility <> 'confidential')
                     OR (d.collection_id <> 'user-root' AND d.visibility = 'shared')
                     OR (d.collection_id = ?3 AND c.state = 'attached'
                         AND d.visibility IN ('project-private', 'confidential'))
                   )
                 ORDER BY
                   CASE WHEN d.collection_id = ?3 THEN 0
                        WHEN d.collection_id = 'user-root' THEN 1
                        ELSE 2 END,
                   COALESCE(c.source_project_id, 'user-root'), d.document_id
                 LIMIT ?4",
            )
            .map_err(sqlite_error)?;
        let rows = statement
            .query_map(
                params![tag, category, current_collection_id, sql_limit],
                wiki_page_candidate_from_row,
            )
            .map_err(sqlite_error)?;
        candidates.extend(
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_error)?,
        );
    }
    candidates
        .into_iter()
        .map(|candidate| {
            let tags = load_item_values(
                &connection,
                "tags",
                "tag",
                "document",
                &candidate.document_id,
            )?;
            let aliases = load_item_values(
                &connection,
                "aliases",
                "alias",
                "document",
                &candidate.document_id,
            )?;
            let sources = load_sources(&connection, "document", &candidate.document_id)?;
            Ok(WikiPageQueryHit {
                document_id: candidate.document_id,
                collection_id: candidate.collection_id,
                source_project_id: candidate.source_project_id,
                kind: candidate.kind,
                category: candidate.category,
                summary: candidate.summary,
                locator: candidate.locator,
                digest: candidate.digest,
                visibility: candidate.visibility,
                tags,
                aliases,
                sources,
                rank: candidate.rank,
            })
        })
        .collect()
}

/// Create an idempotent, inference-free plan for one remember request.
///
/// # Errors
///
/// Returns an error for invalid or sensitive input, conflicting current truth,
/// an invalid supersede set, or a stale expected digest.
///
/// # Panics
///
/// Panics only if an internally resolved supersede claim disappears from the same
/// immutable active set.
pub fn plan_remember(
    existing: &[CanonicalClaim],
    request: &RememberRequest,
    revision: u64,
) -> Result<RememberPlan, RagError> {
    plan_remember_published(existing, request, revision, &BTreeSet::new())
}

/// [`plan_remember`] with the claims the cloud has now, for the one exception of the
/// "keep only here" mark ([`inherits_keep_here`]).
///
/// # Errors
///
/// As [`plan_remember`].
///
/// # Panics
///
/// As [`plan_remember`].
#[allow(clippy::too_many_lines)]
pub fn plan_remember_published(
    existing: &[CanonicalClaim],
    request: &RememberRequest,
    revision: u64,
    published: &BTreeSet<String>,
) -> Result<RememberPlan, RagError> {
    validate_remember_request(request, revision)?;
    let mut supersedes = request.supersedes.clone();
    supersedes.sort();
    supersedes.dedup();

    let mut seed = CanonicalClaim {
        claim_id: request.claim_id.clone().unwrap_or_default(),
        claim_key: request.claim_key.clone(),
        collection_id: request.collection_id.clone(),
        document_id: None,
        locator: request.locator.clone(),
        kind: request.kind,
        status: request.status,
        visibility: request.visibility,
        normalized_fact: request.normalized_fact.trim().to_owned(),
        subject: request.subject.clone(),
        provenance: request.provenance.clone(),
        scan_metadata: None,
        revision,
        sources: sorted_unique(request.sources.clone()),
        supersedes,
        replacement: None,
        observed_at: request.observed_at.clone(),
        verified_at: request.verified_at.clone(),
        digest: String::new(),
        // An empty lifetime is a removal request; a new claim never stores it.
        lifetime: request
            .lifetime
            .clone()
            .filter(|lifetime| !lifetime.is_unused()),
    };
    // The subject is a mutable label: it never changes a claim's identity.
    let mut identity_seed = seed.clone();
    identity_seed.subject = None;
    let pre_id_digest = claim_digest(&identity_seed);
    if seed.claim_id.is_empty() {
        seed.claim_id = format!("claim-{}", raw_digest(&pre_id_digest));
        seed.locator = format!(
            ".hive/knowledge/Claims/{}/{}.md",
            seed.collection_id, seed.claim_id
        );
    }
    seed.digest = claim_digest(&seed);
    validate_claim(&seed)?;

    let active = existing
        .iter()
        .filter(|claim| {
            claim.collection_id == request.collection_id
                && claim.status != AssertionStatus::Superseded
        })
        .collect::<Vec<_>>();
    if seed.supersedes.is_empty() {
        if let Some(same) = active.iter().find(|claim| {
            claim.claim_key == seed.claim_key && claim.normalized_fact == seed.normalized_fact
        }) {
            // A changed visibility, status, kind or time is a new truth, never a silent no-op.
            if same.kind != seed.kind
                || same.status != seed.status
                || same.visibility != seed.visibility
                || same.observed_at != seed.observed_at
                || same.verified_at != seed.verified_at
                || same.scan_metadata != seed.scan_metadata
            {
                return Err(RagError::Conflict(format!(
                    "current truth `{}` already has an active claim with different metadata; provide explicit supersedes",
                    seed.claim_key
                )));
            }
            // Changing another setting never removes the mark.
            if is_kept_here(same) && request.lifetime.is_some() {
                let mut lifetime = seed.lifetime.take().unwrap_or_default();
                lifetime.keep_here = true;
                seed.lifetime = Some(lifetime);
            }
            // Same truth restated: no subject keeps the stored one, a new subject relabels it.
            // Lifetime metadata works the same way (S7): none keeps it, new metadata relabels.
            let lifetime_same = request.lifetime.is_none() || same.lifetime == seed.lifetime;
            if (seed.subject.is_none() || same.subject == seed.subject) && lifetime_same {
                return Ok(RememberPlan {
                    disposition: RememberDisposition::Noop,
                    new_claim: None,
                    superseded_claims: Vec::new(),
                    missing_replacement: None,
                });
            }
            let mut relabeled = (*same).clone();
            if seed.subject.is_some() {
                relabeled.subject.clone_from(&seed.subject);
            }
            if request.lifetime.is_some() {
                relabeled.lifetime.clone_from(&seed.lifetime);
            }
            relabeled.revision = revision;
            relabeled.digest = claim_digest(&relabeled);
            validate_claim(&relabeled)?;
            return Ok(RememberPlan {
                disposition: RememberDisposition::Update,
                new_claim: Some(relabeled),
                superseded_claims: Vec::new(),
                missing_replacement: None,
            });
        }
    }

    let mut missing_replacement = None;
    if let Some(collision) = existing
        .iter()
        .find(|claim| claim.claim_id == seed.claim_id && claim.digest != seed.digest)
    {
        // The same fact said again after the file of its replacement disappeared (OV170-453):
        // the ID is taken by this very fact, so it becomes the current answer again.
        let lost = lost_replacement(existing, &active, &seed, collision);
        let Some(lost) = lost else {
            return Err(RagError::Conflict(format!(
                "claim_id `{}` already refers to digest {}",
                collision.claim_id, collision.digest
            )));
        };
        missing_replacement = Some(lost);
        revive_labels(&mut seed, collision);
        if is_kept_here(collision) {
            set_kept_here(&mut seed, true);
        }
        validate_claim(&seed)?;
    }

    let mut superseded_claims = Vec::new();
    let mut targets = Vec::new();
    for superseded_id in &seed.supersedes {
        let claim = active
            .iter()
            .find(|claim| claim.claim_id == *superseded_id)
            .ok_or_else(|| {
                RagError::Conflict(format!(
                    "superseded claim `{superseded_id}` is not active in collection `{}`",
                    seed.collection_id
                ))
            })?;
        if claim.claim_key != seed.claim_key {
            return Err(RagError::Conflict(format!(
                "claim `{superseded_id}` has a different current-truth key"
            )));
        }
        targets.push(*claim);
        let mut rewritten = (*claim).clone();
        rewritten.status = AssertionStatus::Superseded;
        rewritten.replacement = Some(seed.claim_id.clone());
        rewritten.revision = revision;
        rewritten.digest = claim_digest(&rewritten);
        superseded_claims.push(rewritten);
    }
    // A marked target decides the mark of the successor. Without one the request keeps its own.
    if targets.iter().any(|claim| is_kept_here(claim)) {
        let kept = inherits_keep_here(targets, &seed.normalized_fact, published);
        set_kept_here(&mut seed, kept);
    }
    if let Some(expected) = &request.expected_active_digest {
        if superseded_claims.len() != 1 {
            return Err(RagError::Conflict(
                "expected_active_digest requires exactly one superseded claim".to_owned(),
            ));
        }
        let original = active
            .iter()
            .find(|claim| claim.claim_id == seed.supersedes[0])
            .expect("superseded claim was resolved");
        if original.digest != *expected {
            return Err(RagError::Conflict(format!(
                "active claim digest changed: expected {expected}, found {}",
                original.digest
            )));
        }
    }
    if seed.supersedes.is_empty()
        && active.iter().any(|claim| {
            claim.claim_key == seed.claim_key && claim.normalized_fact != seed.normalized_fact
        })
    {
        return Err(RagError::Conflict(format!(
            "current truth `{}` already has a divergent active claim; provide explicit supersedes",
            seed.claim_key
        )));
    }

    Ok(RememberPlan {
        disposition: if superseded_claims.is_empty() {
            RememberDisposition::Insert
        } else {
            RememberDisposition::Supersede
        },
        new_claim: Some(seed),
        superseded_claims,
        missing_replacement,
    })
}

/// The missing claim that had replaced `stored`, when the fact in `seed` may become current
/// again: nothing else holds the key now, and the chain of replacements ends at an ID that has
/// no claim. A chain that ends anywhere else keeps the earlier answer replaced.
fn lost_replacement(
    existing: &[CanonicalClaim],
    active: &[&CanonicalClaim],
    seed: &CanonicalClaim,
    stored: &CanonicalClaim,
) -> Option<String> {
    let same_fact = stored.status == AssertionStatus::Superseded
        && stored.collection_id == seed.collection_id
        && stored.claim_key == seed.claim_key
        && stored.normalized_fact == seed.normalized_fact
        && stored.kind == seed.kind
        && stored.visibility == seed.visibility
        && stored.supersedes.is_empty()
        && seed.supersedes.is_empty();
    if !same_fact || active.iter().any(|claim| claim.claim_key == seed.claim_key) {
        return None;
    }
    let mut next = stored.replacement.as_ref()?;
    let mut visited = BTreeSet::new();
    while visited.insert(next) {
        let Some(claim) = existing.iter().find(|claim| claim.claim_id == *next) else {
            return Some(next.clone());
        };
        if claim.status != AssertionStatus::Superseded {
            return None;
        }
        next = claim.replacement.as_ref()?;
    }
    None
}

/// Keep the labels of the stored claim that the request leaves out. An end date, a
/// deprecation or a pin does not come back: each would change what the restated fact does.
fn revive_labels(seed: &mut CanonicalClaim, stored: &CanonicalClaim) {
    if seed.subject.is_none() {
        seed.subject.clone_from(&stored.subject);
    }
    if seed.lifetime.is_none() {
        seed.lifetime = stored
            .lifetime
            .clone()
            .map(|lifetime| ClaimLifetime {
                expires_at: None,
                deprecated: None,
                pinned: false,
                ..lifetime
            })
            .filter(|lifetime| !lifetime.is_unused());
    }
    seed.digest = claim_digest(seed);
}

/// Maximum number of facts accepted by one batch remember request.
pub const MAX_REMEMBER_BATCH: usize = 8;

/// Plan several independent remember requests against one canonical snapshot.
///
/// Each request is planned against the snapshot plus every earlier plan in the batch,
/// so the result is identical to applying the requests one by one. Two requests for the
/// same collection and current-truth key are rejected because their order would decide
/// the surviving truth. Any failure rejects the whole batch.
///
/// # Errors
///
/// Returns an error for an empty or oversized batch, a duplicate current-truth key, or
/// any request rejected by [`plan_remember`].
pub fn plan_remember_batch(
    existing: &[CanonicalClaim],
    requests: &[RememberRequest],
    revision: u64,
) -> Result<Vec<RememberPlan>, RagError> {
    if requests.is_empty() {
        return Err(RagError::InvalidInput(
            "remember batch requires at least one fact".to_owned(),
        ));
    }
    if requests.len() > MAX_REMEMBER_BATCH {
        return Err(RagError::InvalidInput(format!(
            "remember batch accepts at most {MAX_REMEMBER_BATCH} facts"
        )));
    }
    let mut keys = BTreeSet::new();
    for request in requests {
        if !keys.insert((request.collection_id.as_str(), request.claim_key.as_str())) {
            return Err(RagError::InvalidInput(format!(
                "remember batch repeats current-truth key `{}`",
                request.claim_key
            )));
        }
    }
    let mut working = existing.to_vec();
    let mut plans = Vec::with_capacity(requests.len());
    for (index, request) in requests.iter().enumerate() {
        let plan = plan_remember(&working, request, revision).map_err(|error| match error {
            RagError::InvalidInput(message) => {
                RagError::InvalidInput(format!("batch fact {}: {message}", index + 1))
            }
            RagError::Conflict(message) => {
                RagError::Conflict(format!("batch fact {}: {message}", index + 1))
            }
            other => other,
        })?;
        for rewritten in &plan.superseded_claims {
            if let Some(slot) = working
                .iter_mut()
                .find(|claim| claim.claim_id == rewritten.claim_id)
            {
                *slot = rewritten.clone();
            }
        }
        if let Some(new_claim) = &plan.new_claim {
            if let Some(slot) = working
                .iter_mut()
                .find(|claim| claim.claim_id == new_claim.claim_id)
            {
                *slot = new_claim.clone();
            } else {
                working.push(new_claim.clone());
            }
        }
        plans.push(plan);
    }
    Ok(plans)
}

fn serde_label<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Turn a changed simple-path fact into a replacement of its key (OV170-076 S2).
///
/// Finds the active claims in the request's collection that share its current-truth key
/// but state a different fact. When there are none, or the request already names
/// `supersedes`, the request is left unchanged. Otherwise:
///
/// - an omitted kind (`kind_given == false`) takes the kind of the active claims under
///   the key when they agree, also when the fact is unchanged;
/// - every target must then have the request's kind and visibility, be `user-stated`
///   and carry no scan metadata, or the call fails with a conflict that names the
///   stored values, so a reviewed or differently classified truth is never replaced by
///   one quick statement;
/// - `supersedes` becomes the sorted target IDs;
/// - an omitted subject takes the targets' subject when they agree.
///
/// # Errors
///
/// Returns [`RagError::Conflict`] when a target cannot be replaced automatically.
pub fn resolve_same_key_replacement(
    existing: &[CanonicalClaim],
    request: &mut RememberRequest,
    kind_given: bool,
) -> Result<(), RagError> {
    if !request.supersedes.is_empty() {
        return Ok(());
    }
    let fact = request.normalized_fact.trim().to_owned();
    let same_key = existing
        .iter()
        .filter(|claim| {
            claim.collection_id == request.collection_id
                && claim.status != AssertionStatus::Superseded
                && claim.claim_key == request.claim_key
        })
        .collect::<Vec<_>>();
    // An omitted kind follows the stored truth, so restating or changing a fact never
    // fails only because the default kind differs.
    if let Some(stored) = same_key.first() {
        if !kind_given && same_key.iter().all(|claim| claim.kind == stored.kind) {
            request.kind = stored.kind;
        }
    }
    let targets = same_key
        .into_iter()
        .filter(|claim| claim.normalized_fact != fact)
        .collect::<Vec<_>>();
    let Some(first) = targets.first() else {
        return Ok(());
    };
    for claim in &targets {
        if claim.status != AssertionStatus::UserStated || claim.scan_metadata.is_some() {
            return Err(RagError::Conflict(format!(
                "current truth `{}` is held by `{}` claim `{}`; only user-stated claims are replaced automatically. Use a strict --request with supersedes",
                request.claim_key,
                serde_label(&claim.status),
                claim.claim_id
            )));
        }
        if claim.kind != request.kind || claim.visibility != request.visibility {
            // Only a kind mismatch is fixed by restating with the stored kind; a different
            // visibility needs an explicit strict request.
            let remedy = if claim.kind == request.kind {
                "Use a strict --request with supersedes".to_owned()
            } else {
                format!(
                    "Record it again with the stored kind `{}` (--kind, or `kind` in a batch), or use a strict --request with supersedes",
                    serde_label(&claim.kind)
                )
            };
            return Err(RagError::Conflict(format!(
                "current truth `{}` already has an active `{}` claim with `{}` visibility; this fact is `{}` with `{}` visibility. {remedy}",
                request.claim_key,
                serde_label(&claim.kind),
                serde_label(&claim.visibility),
                serde_label(&request.kind),
                serde_label(&request.visibility),
            )));
        }
    }
    let mut ids = targets
        .iter()
        .map(|claim| claim.claim_id.clone())
        .collect::<Vec<_>>();
    ids.sort();
    request.supersedes = ids;
    if request.subject.is_none() && targets.iter().all(|claim| claim.subject == first.subject) {
        request.subject.clone_from(&first.subject);
    }
    Ok(())
}

/// One existing subject offered while recording a fact.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SubjectSuggestion {
    /// Existing subject.
    pub subject: String,
    /// Active claims already filed under the subject.
    pub active_claims: usize,
    /// Distinct words the fact shares with the subject and its facts.
    pub shared_words: usize,
}

/// Subject guidance for one fact: known subjects to reuse and near duplicates to avoid.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SubjectAdvice {
    /// Subject requested for the fact, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<String>,
    /// Whether the requested subject already holds an active claim.
    pub existing: bool,
    /// Existing subjects ranked by shared words.
    pub suggestions: Vec<SubjectSuggestion>,
    /// Existing subjects that look like a different spelling of the requested subject.
    pub near_duplicates: Vec<String>,
}

fn subject_words(text: &str) -> BTreeSet<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect()
}

fn compact_subject(subject: &str) -> String {
    subject
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// Rank existing subjects for a fact and flag near-duplicate spellings, without inference.
///
/// Only active claims of `collection_id` count. The result is deterministic for the same
/// claims and input.
#[must_use]
pub fn advise_subject(
    existing: &[CanonicalClaim],
    collection_id: &str,
    fact: &str,
    requested: Option<&str>,
    limit: usize,
) -> SubjectAdvice {
    let mut subjects: BTreeMap<&str, (usize, BTreeSet<String>)> = BTreeMap::new();
    // Deprecated claims (S9) no longer count toward a subject.
    for claim in existing
        .iter()
        .filter(|claim| claim.collection_id == collection_id && !is_retired(claim))
    {
        if let Some(subject) = claim.subject.as_deref() {
            let entry = subjects.entry(subject).or_default();
            entry.0 += 1;
            entry
                .1
                .extend(subject_words(&subject_search_words(subject)));
            entry.1.extend(subject_words(&claim.normalized_fact));
        }
    }
    let mut wanted = subject_words(fact);
    if let Some(subject) = requested {
        wanted.extend(subject_words(&subject_search_words(subject)));
    }
    let mut suggestions = subjects
        .iter()
        .map(|(subject, (count, words))| SubjectSuggestion {
            subject: (*subject).to_owned(),
            active_claims: *count,
            shared_words: words.intersection(&wanted).count(),
        })
        .filter(|suggestion| suggestion.shared_words > 0)
        .collect::<Vec<_>>();
    suggestions.sort_by(|left, right| {
        right
            .shared_words
            .cmp(&left.shared_words)
            .then(right.active_claims.cmp(&left.active_claims))
            .then(left.subject.cmp(&right.subject))
    });
    suggestions.truncate(limit);
    // Only a different spelling of the same words counts: `design/visualstyle` vs
    // `design/visual-style`. Shared leaves such as `ops/release` and `workflow/release` differ.
    let near_duplicates = requested.map_or_else(Vec::new, |requested| {
        subjects
            .keys()
            .filter(|subject| **subject != requested)
            .filter(|subject| compact_subject(subject) == compact_subject(requested))
            .map(|subject| (*subject).to_owned())
            .collect()
    });
    SubjectAdvice {
        requested: requested.map(str::to_owned),
        existing: requested.is_some_and(|subject| subjects.contains_key(subject)),
        suggestions,
        near_duplicates,
    }
}

/// Rule-based first-pass subject for an existing claim, before host review.
///
/// The first two meaningful ASCII words of the claim key form the subject. A key without
/// such words gets no proposal: a shared catch-all subject would group unrelated facts.
#[must_use]
pub fn propose_subject(claim: &CanonicalClaim) -> Option<String> {
    const STOPWORDS: [&str; 10] = [
        "the", "and", "to", "of", "for", "a", "an", "user", "hive", "is",
    ];
    let words = claim
        .claim_key
        .split(|character: char| !character.is_ascii_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|word| {
            word.len() >= 2
                && !word.bytes().all(|byte| byte.is_ascii_digit())
                && (word.len() < 16 || !word.bytes().all(|byte| byte.is_ascii_hexdigit()))
                && !STOPWORDS.contains(&word.as_str())
        })
        .map(|word| {
            word.chars()
                .take(MAX_SUBJECT_SEGMENT_BYTES)
                .collect::<String>()
        })
        .take(2)
        .collect::<Vec<_>>();
    let candidate = words.join("/");
    (!words.is_empty() && validate_subject(&candidate).is_ok()).then_some(candidate)
}

/// Select active current truth without interpreting or merging claim text.
#[must_use]
pub fn current_truth(claims: &[CanonicalClaim], collection_id: &str) -> CurrentTruth {
    let mut active_claims = claims
        .iter()
        .filter(|claim| claim.collection_id == collection_id && !is_retired(claim))
        .cloned()
        .collect::<Vec<_>>();
    active_claims.sort_by(|left, right| {
        left.claim_key
            .cmp(&right.claim_key)
            .then_with(|| left.claim_id.cmp(&right.claim_id))
    });
    let mut by_key = BTreeMap::<String, BTreeMap<String, Vec<String>>>::new();
    for claim in &active_claims {
        by_key
            .entry(claim.claim_key.clone())
            .or_default()
            .entry(claim.digest.clone())
            .or_default()
            .push(claim.claim_id.clone());
    }
    let conflicts = by_key
        .into_iter()
        .filter_map(|(key, digests)| {
            (digests.len() > 1).then(|| {
                let mut ids = digests.into_values().flatten().collect::<Vec<_>>();
                ids.sort();
                (key, ids)
            })
        })
        .collect();
    CurrentTruth {
        active_claims,
        conflicts,
    }
}

/// Validate and canonicalize a crash-recovery journal.
///
/// # Errors
///
/// Returns an error for invalid generations, digests, locators, or an empty journal.
pub fn canonicalize_dirty_journal(journal: &DirtyJournal) -> Result<DirtyJournal, RagError> {
    if journal.base_generation == 0 || journal.target_generation <= journal.base_generation {
        return Err(RagError::InvalidInput(
            "dirty journal target_generation must advance a non-zero base_generation".to_owned(),
        ));
    }
    validate_sha256("base_manifest_digest", &journal.base_manifest_digest)?;
    if journal.entries.is_empty() {
        return Err(RagError::InvalidInput(
            "dirty journal requires at least one canonical entry".to_owned(),
        ));
    }
    let mut canonical = journal.clone();
    for entry in &canonical.entries {
        validate_bounded_text("dirty collection_id", &entry.collection_id, 256)?;
        validate_locator(&entry.locator)?;
        validate_sha256("target_digest", &entry.target_digest)?;
    }
    canonical.entries.sort();
    canonical.entries.dedup();
    Ok(canonical)
}

/// Record a dirty journal inside an open disposable projection before canonical writes.
///
/// # Errors
///
/// Returns an error when the journal is invalid or the `SQLite` transaction fails.
pub fn write_dirty_journal(
    connection: &mut Connection,
    journal: &DirtyJournal,
) -> Result<(), RagError> {
    let canonical = canonicalize_dirty_journal(journal)?;
    let transaction = connection.transaction().map_err(sqlite_error)?;
    transaction
        .execute("DELETE FROM dirty_journal", [])
        .map_err(sqlite_error)?;
    let payload = serde_json::to_string(&canonical)
        .map_err(|error| RagError::InvalidInput(format!("serialize dirty journal: {error}")))?;
    transaction
        .execute(
            "INSERT INTO dirty_journal (singleton, base_generation, target_generation, base_manifest_digest, payload) VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                sql_i64("dirty base_generation", canonical.base_generation)?,
                sql_i64("dirty target_generation", canonical.target_generation)?,
                canonical.base_manifest_digest,
                payload
            ],
        )
        .map_err(sqlite_error)?;
    transaction.commit().map_err(sqlite_error)
}

/// Clear a dirty journal only after the rebuilt projection is verified and published.
///
/// # Errors
///
/// Returns an error when the `SQLite` update fails.
pub fn clear_dirty_journal(connection: &Connection) -> Result<(), RagError> {
    connection
        .execute("DELETE FROM dirty_journal", [])
        .map_err(sqlite_error)?;
    Ok(())
}

/// Decide recovery from indexed lineage, an optional journal, and canonical manifest.
#[must_use]
pub fn dirty_recovery_decision(
    indexed_manifest: &GenerationManifest,
    journal: Option<&DirtyJournal>,
    canonical_manifest: &GenerationManifest,
) -> DirtyRecoveryDecision {
    let Some(journal) = journal else {
        return if indexed_manifest == canonical_manifest {
            DirtyRecoveryDecision::Clean
        } else {
            DirtyRecoveryDecision::RebuildRequired
        };
    };
    if journal.base_generation != indexed_manifest.generation
        || journal.base_manifest_digest != indexed_manifest.logical_digest
        || journal.target_generation <= journal.base_generation
    {
        return DirtyRecoveryDecision::Conflict;
    }
    DirtyRecoveryDecision::RebuildRequired
}

fn canonicalize_snapshot(snapshot: &RagSnapshot) -> Result<RagSnapshot, RagError> {
    if snapshot.schema_version != RAG_SCHEMA_VERSION {
        return Err(RagError::InvalidInput(format!(
            "unsupported RAG schema_version {}",
            snapshot.schema_version
        )));
    }
    if snapshot.generation == 0 {
        return Err(RagError::InvalidInput(
            "RAG generation must be greater than zero".to_owned(),
        ));
    }
    let mut canonical = snapshot.clone();
    canonical.registry = canonical
        .registry
        .canonicalized()
        .map_err(|error| RagError::InvalidInput(error.to_string()))?;
    let collection_ids = canonical
        .registry
        .collections
        .iter()
        .map(|collection| collection.collection_id.as_str())
        .collect::<BTreeSet<_>>();
    let collection_visibilities = canonical
        .registry
        .collections
        .iter()
        .map(|collection| {
            (
                collection.collection_id.as_str(),
                RagVisibility::from(collection.default_visibility),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut document_ids = BTreeSet::new();
    for document in &mut canonical.documents {
        validate_document(document, &collection_ids)?;
        if collection_visibilities.get(document.collection_id.as_str())
            != Some(&document.visibility)
        {
            return Err(RagError::InvalidInput(format!(
                "document `{}` visibility must match its collection",
                document.document_id
            )));
        }
        if !document_ids.insert(document.document_id.clone()) {
            return Err(RagError::InvalidInput(format!(
                "duplicate document_id `{}`",
                document.document_id
            )));
        }
        document.tags = sorted_unique(std::mem::take(&mut document.tags));
        document.aliases = sorted_unique(std::mem::take(&mut document.aliases));
        document.links = sorted_unique(std::mem::take(&mut document.links));
        document.sources = sorted_unique(std::mem::take(&mut document.sources));
    }
    canonical
        .documents
        .sort_by(|left, right| left.document_id.cmp(&right.document_id));

    let mut claim_ids = BTreeSet::new();
    for claim in &mut canonical.claims {
        validate_claim(claim)?;
        if !collection_ids.contains(claim.collection_id.as_str()) {
            return Err(RagError::InvalidInput(format!(
                "claim `{}` references unknown collection `{}`",
                claim.claim_id, claim.collection_id
            )));
        }
        if claim
            .document_id
            .as_ref()
            .is_some_and(|document_id| !document_ids.contains(document_id))
        {
            return Err(RagError::InvalidInput(format!(
                "claim `{}` references unknown document",
                claim.claim_id
            )));
        }
        if !claim_ids.insert(claim.claim_id.clone()) {
            return Err(RagError::InvalidInput(format!(
                "duplicate claim_id `{}`",
                claim.claim_id
            )));
        }
        claim.sources = sorted_unique(std::mem::take(&mut claim.sources));
        claim.supersedes = sorted_unique(std::mem::take(&mut claim.supersedes));
    }
    canonical
        .claims
        .sort_by(|left, right| left.claim_id.cmp(&right.claim_id));
    Ok(canonical)
}

fn generation_manifest(snapshot: &RagSnapshot) -> Result<GenerationManifest, RagError> {
    let entries = manifest_entries(snapshot);
    let collections = snapshot
        .registry
        .collections
        .iter()
        .map(|collection| {
            (
                &collection.collection_id,
                collection.kind,
                collection.state,
                &collection.aliases,
                &collection.source_project_id,
                collection.default_visibility,
            )
        })
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&(
        RAG_SCHEMA_VERSION,
        snapshot.generation,
        collections,
        &entries,
    ))
    .map_err(|error| RagError::InvalidInput(format!("serialize generation manifest: {error}")))?;
    Ok(GenerationManifest {
        schema_version: RAG_SCHEMA_VERSION,
        generation: snapshot.generation,
        logical_digest: sha256_digest(&bytes),
        entry_count: entries.len(),
        sqlite_digest: String::new(),
    })
}

fn manifest_entries(snapshot: &RagSnapshot) -> Vec<ManifestEntry> {
    let mut entries = snapshot
        .documents
        .iter()
        .map(|document| ManifestEntry {
            collection_id: document.collection_id.clone(),
            item_kind: "document".to_owned(),
            item_id: document.document_id.clone(),
            locator: document.locator.clone(),
            digest: document.digest.clone(),
            revision: document.revision,
        })
        .chain(snapshot.claims.iter().map(|claim| ManifestEntry {
            collection_id: claim.collection_id.clone(),
            item_kind: "claim".to_owned(),
            item_id: claim.claim_id.clone(),
            locator: claim.locator.clone(),
            digest: claim.digest.clone(),
            revision: claim.revision,
        }))
        .collect::<Vec<_>>();
    entries.sort();
    entries
}

#[allow(clippy::too_many_lines)]
fn initialize_schema(connection: &Connection) -> Result<(), RagError> {
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = OFF;
             PRAGMA synchronous = OFF;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE meta (
                 schema_version INTEGER NOT NULL,
                 generation INTEGER NOT NULL,
                 manifest_digest TEXT NOT NULL,
                 entry_count INTEGER NOT NULL
             );
             CREATE TABLE collections (
                 collection_id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 state TEXT NOT NULL,
                 source_project_id TEXT,
                 default_visibility TEXT NOT NULL
             );
             CREATE TABLE collection_aliases (
                 collection_id TEXT NOT NULL REFERENCES collections(collection_id),
                 alias TEXT NOT NULL,
                 alias_folded TEXT NOT NULL,
                 PRIMARY KEY (collection_id, alias_folded)
             );
             CREATE INDEX collection_aliases_folded ON collection_aliases(alias_folded);
             CREATE TABLE documents (
                 document_id TEXT PRIMARY KEY,
                 collection_id TEXT NOT NULL REFERENCES collections(collection_id),
                 locator TEXT NOT NULL,
                 title TEXT NOT NULL,
                 body TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 category TEXT NOT NULL,
                 digest TEXT NOT NULL,
                 visibility TEXT NOT NULL,
                 language TEXT NOT NULL,
                 revision INTEGER NOT NULL,
                 replacement TEXT
             );
             CREATE INDEX documents_category ON documents(category, collection_id, document_id);
             CREATE INDEX documents_chunk_integrity
                 ON documents(document_id, collection_id, visibility);
             CREATE VIRTUAL TABLE documents_fts USING fts5(
                 title,
                 body,
                 tags,
                 aliases,
                 content = '',
                 tokenize = 'unicode61 remove_diacritics 2'
             );
             CREATE TABLE claims (
                 claim_id TEXT PRIMARY KEY,
                 claim_key TEXT NOT NULL,
                 collection_id TEXT NOT NULL REFERENCES collections(collection_id),
                 document_id TEXT,
                 locator TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 status TEXT NOT NULL,
                 visibility TEXT NOT NULL,
                 normalized_fact TEXT NOT NULL,
                 provenance_json TEXT NOT NULL,
                 scan_metadata_json TEXT,
                 revision INTEGER NOT NULL,
                 digest TEXT NOT NULL,
                 replacement TEXT
             );
             CREATE INDEX claims_current_truth ON claims(collection_id, claim_key, status);
             CREATE TABLE chunks (
                 chunk_id TEXT PRIMARY KEY,
                 item_kind TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 collection_id TEXT NOT NULL REFERENCES collections(collection_id),
                 ordinal INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 text TEXT NOT NULL,
                 locator TEXT NOT NULL,
                 digest TEXT NOT NULL,
                 visibility TEXT NOT NULL,
                 language TEXT NOT NULL,
                 tags TEXT NOT NULL,
                 aliases TEXT NOT NULL,
                 claim_kind TEXT,
                 assertion_status TEXT,
                 scan_metadata_json TEXT,
                 revision INTEGER NOT NULL,
                 replacement TEXT,
                 untrusted_content INTEGER NOT NULL CHECK (untrusted_content = 1),
                 UNIQUE (item_kind, item_id, ordinal)
             );
             CREATE INDEX chunks_integrity
                 ON chunks(item_kind, item_id, collection_id, visibility, claim_kind, assertion_status);
             CREATE INDEX chunks_partition
                 ON chunks(collection_id, visibility, chunk_id);
             CREATE INDEX chunks_invalid_kind
                 ON chunks(item_kind) WHERE item_kind NOT IN ('document', 'claim');
             CREATE VIRTUAL TABLE chunks_fts USING fts5(
                 title,
                 text,
                 tags,
                 aliases,
                 content = '',
                 tokenize = 'unicode61 remove_diacritics 2'
             );
             CREATE TABLE tags (
                 item_kind TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 tag TEXT NOT NULL,
                 PRIMARY KEY (item_kind, item_id, tag)
             );
             CREATE TABLE aliases (
                 item_kind TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 alias TEXT NOT NULL,
                 alias_folded TEXT NOT NULL,
                 PRIMARY KEY (item_kind, item_id, alias_folded)
             );
             CREATE INDEX aliases_folded ON aliases(alias_folded);
             CREATE TABLE links (
                 item_kind TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 locator TEXT NOT NULL,
                 PRIMARY KEY (item_kind, item_id, locator)
             );
             CREATE TABLE sources (
                 item_kind TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 locator TEXT NOT NULL,
                 PRIMARY KEY (item_kind, item_id, locator)
             );
             CREATE TABLE replacements (
                 item_kind TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 replacement TEXT NOT NULL,
                 PRIMARY KEY (item_kind, item_id)
             );
             CREATE TABLE generation_manifest (
                 collection_id TEXT NOT NULL,
                 item_kind TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 locator TEXT NOT NULL,
                 digest TEXT NOT NULL,
                 revision INTEGER NOT NULL,
                 PRIMARY KEY (item_kind, item_id)
             );
             CREATE TABLE dirty_journal (
                 singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                 base_generation INTEGER NOT NULL,
                 target_generation INTEGER NOT NULL,
                 base_manifest_digest TEXT NOT NULL,
                 payload TEXT NOT NULL
             );",
        )
        .map_err(sqlite_error)
}

fn insert_collection(
    connection: &Connection,
    collection: &CollectionRecord,
) -> Result<(), RagError> {
    connection
        .execute(
            "INSERT INTO collections (collection_id, kind, state, source_project_id, default_visibility) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                collection.collection_id,
                collection_kind_str(collection.kind),
                collection_state_str(collection.state),
                collection.source_project_id,
                collection_visibility_str(collection.default_visibility)
            ],
        )
        .map_err(sqlite_error)?;
    for alias in &collection.aliases {
        connection
            .execute(
                "INSERT INTO collection_aliases (collection_id, alias, alias_folded) VALUES (?1, ?2, ?3)",
                params![collection.collection_id, alias, folded_alias(alias)],
            )
            .map_err(sqlite_error)?;
    }
    Ok(())
}

fn insert_document(connection: &Connection, document: &CanonicalDocument) -> Result<(), RagError> {
    connection
        .execute(
            "INSERT INTO documents (document_id, collection_id, locator, title, body, kind, category, digest, visibility, language, revision, replacement) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                document.document_id,
                document.collection_id,
                document.locator,
                document.title,
                document.body,
                document.kind,
                document.category,
                document.digest,
                document.visibility.as_str(),
                document.language.as_str(),
                sql_i64("document revision", document.revision)?,
                document.replacement
            ],
        )
        .map_err(sqlite_error)?;
    connection
        .execute(
            "INSERT INTO documents_fts (rowid, title, body, tags, aliases) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                connection.last_insert_rowid(),
                document.title,
                document.body,
                document.tags.join(" "),
                document.aliases.join(" ")
            ],
        )
        .map_err(sqlite_error)?;
    insert_search_metadata(
        connection,
        "document",
        &document.document_id,
        &document.tags,
        &document.aliases,
        &document.links,
        &document.sources,
        document.replacement.as_deref(),
    )
}

fn insert_document_manifest(
    connection: &Connection,
    document: &CanonicalDocument,
) -> Result<(), RagError> {
    connection
        .execute(
            "INSERT INTO generation_manifest (collection_id, item_kind, item_id, locator, digest, revision) VALUES (?1, 'document', ?2, ?3, ?4, ?5)",
            params![
                document.collection_id,
                document.document_id,
                document.locator,
                document.digest,
                sql_i64("manifest revision", document.revision)?,
            ],
        )
        .map_err(sqlite_error)?;
    Ok(())
}

fn delete_document_projection(
    connection: &Connection,
    document: &CanonicalDocument,
) -> Result<(), RagError> {
    let document_rowid: i64 = connection
        .query_row(
            "SELECT rowid FROM documents WHERE document_id = ?1",
            [&document.document_id],
            |row| row.get(0),
        )
        .map_err(sqlite_error)?;
    connection
        .execute(
            "INSERT INTO documents_fts(documents_fts, rowid, title, body, tags, aliases) VALUES ('delete', ?1, ?2, ?3, ?4, ?5)",
            params![
                document_rowid,
                document.title,
                document.body,
                document.tags.join(" "),
                document.aliases.join(" "),
            ],
        )
        .map_err(sqlite_error)?;
    for chunk in document_chunks(document) {
        let chunk_rowid: i64 = connection
            .query_row(
                "SELECT rowid FROM chunks WHERE chunk_id = ?1",
                [&chunk.chunk_id],
                |row| row.get(0),
            )
            .map_err(sqlite_error)?;
        connection
            .execute(
                "INSERT INTO chunks_fts(chunks_fts, rowid, title, text, tags, aliases) VALUES ('delete', ?1, ?2, ?3, ?4, ?5)",
                params![chunk_rowid, chunk.title, chunk.text, chunk.tags, chunk.aliases],
            )
            .map_err(sqlite_error)?;
    }
    connection
        .execute(
            "DELETE FROM chunks WHERE item_kind = 'document' AND item_id = ?1",
            [&document.document_id],
        )
        .map_err(sqlite_error)?;
    for table in ["tags", "aliases", "links", "sources", "replacements"] {
        connection
            .execute(
                &format!("DELETE FROM {table} WHERE item_kind = 'document' AND item_id = ?1"),
                [&document.document_id],
            )
            .map_err(sqlite_error)?;
    }
    connection
        .execute(
            "DELETE FROM generation_manifest WHERE item_kind = 'document' AND item_id = ?1",
            [&document.document_id],
        )
        .map_err(sqlite_error)?;
    connection
        .execute(
            "DELETE FROM documents WHERE document_id = ?1",
            [&document.document_id],
        )
        .map_err(sqlite_error)?;
    Ok(())
}

fn insert_claim(connection: &Connection, claim: &CanonicalClaim) -> Result<(), RagError> {
    let provenance = serde_json::to_string(&claim.provenance)
        .map_err(|error| RagError::InvalidInput(format!("serialize claim provenance: {error}")))?;
    let scan_metadata = claim
        .scan_metadata
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| {
            RagError::InvalidInput(format!("serialize scan claim metadata: {error}"))
        })?;
    connection
        .execute(
            "INSERT INTO claims (claim_id, claim_key, collection_id, document_id, locator, kind, status, visibility, normalized_fact, provenance_json, scan_metadata_json, revision, digest, replacement) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                claim.claim_id,
                claim.claim_key,
                claim.collection_id,
                claim.document_id,
                claim.locator,
                claim.kind.as_str(),
                claim.status.as_str(),
                claim.visibility.as_str(),
                claim.normalized_fact,
                provenance,
                scan_metadata,
                sql_i64("claim revision", claim.revision)?,
                claim.digest,
                claim.replacement
            ],
        )
        .map_err(sqlite_error)?;
    let subject_tags = claim
        .subject
        .as_deref()
        .map(subject_tag)
        .into_iter()
        .collect::<Vec<_>>();
    insert_search_metadata(
        connection,
        "claim",
        &claim.claim_id,
        &subject_tags,
        &[],
        &[],
        &claim.sources,
        claim.replacement.as_deref(),
    )
}

#[allow(clippy::too_many_arguments)]
fn insert_search_metadata(
    connection: &Connection,
    item_kind: &str,
    item_id: &str,
    tags: &[String],
    aliases: &[String],
    links: &[String],
    sources: &[String],
    replacement: Option<&str>,
) -> Result<(), RagError> {
    for tag in tags {
        connection
            .execute(
                "INSERT INTO tags (item_kind, item_id, tag) VALUES (?1, ?2, ?3)",
                params![item_kind, item_id, tag],
            )
            .map_err(sqlite_error)?;
    }
    for alias in aliases {
        connection
            .execute(
                "INSERT INTO aliases (item_kind, item_id, alias, alias_folded) VALUES (?1, ?2, ?3, ?4)",
                params![item_kind, item_id, alias, folded_alias(alias)],
            )
            .map_err(sqlite_error)?;
    }
    for link in links {
        connection
            .execute(
                "INSERT INTO links (item_kind, item_id, locator) VALUES (?1, ?2, ?3)",
                params![item_kind, item_id, link],
            )
            .map_err(sqlite_error)?;
    }
    for source in sources {
        connection
            .execute(
                "INSERT INTO sources (item_kind, item_id, locator) VALUES (?1, ?2, ?3)",
                params![item_kind, item_id, source],
            )
            .map_err(sqlite_error)?;
    }
    if let Some(replacement) = replacement {
        connection
            .execute(
                "INSERT INTO replacements (item_kind, item_id, replacement) VALUES (?1, ?2, ?3)",
                params![item_kind, item_id, replacement],
            )
            .map_err(sqlite_error)?;
    }
    Ok(())
}

fn insert_chunk(connection: &Connection, chunk: &IndexedChunk) -> Result<(), RagError> {
    let scan_metadata = chunk
        .scan_metadata
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| {
            RagError::InvalidInput(format!("serialize scan chunk metadata: {error}"))
        })?;
    connection
        .execute(
            "INSERT INTO chunks (chunk_id, item_kind, item_id, collection_id, ordinal, title, text, locator, digest, visibility, language, tags, aliases, claim_kind, assertion_status, scan_metadata_json, revision, replacement, untrusted_content) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 1)",
            params![
                chunk.chunk_id,
                chunk.item_kind,
                chunk.item_id,
                chunk.collection_id,
                sql_i64_usize("chunk ordinal", chunk.ordinal)?,
                chunk.title,
                chunk.text,
                chunk.locator,
                chunk.digest,
                chunk.visibility.as_str(),
                chunk.language.as_str(),
                chunk.tags,
                chunk.aliases,
                chunk.claim_kind.map(ClaimKind::as_str),
                chunk.assertion_status.map(AssertionStatus::as_str),
                scan_metadata,
                sql_i64("chunk revision", chunk.revision)?,
                chunk.replacement
            ],
        )
        .map_err(sqlite_error)?;
    connection
        .execute(
            "INSERT INTO chunks_fts (rowid, title, text, tags, aliases) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                connection.last_insert_rowid(),
                chunk.title,
                chunk.text,
                chunk.tags,
                chunk.aliases
            ],
        )
        .map_err(sqlite_error)?;
    Ok(())
}

fn document_chunks(document: &CanonicalDocument) -> Vec<IndexedChunk> {
    let tags = document.tags.join(" ");
    let aliases = document.aliases.join(" ");
    split_text_chunks(&document.body)
        .into_iter()
        .enumerate()
        .map(|(ordinal, text)| {
            let material = format!(
                "chunk-v1\0document\0{}\0{ordinal}\0{}\0{text}",
                document.document_id, document.digest
            );
            IndexedChunk {
                chunk_id: format!("chunk-{}", sha256_digest(material.as_bytes())),
                item_kind: "document".to_owned(),
                item_id: document.document_id.clone(),
                collection_id: document.collection_id.clone(),
                ordinal,
                title: document.title.clone(),
                text,
                locator: format!("{}#chunk={ordinal}", document.locator),
                digest: document.digest.clone(),
                visibility: document.visibility,
                language: document.language,
                tags: tags.clone(),
                aliases: aliases.clone(),
                claim_kind: None,
                assertion_status: None,
                scan_metadata: None,
                revision: document.revision,
                replacement: document.replacement.clone(),
            }
        })
        .collect()
}

fn claim_chunk_tags(claim: &CanonicalClaim) -> String {
    match &claim.subject {
        Some(subject) => format!("{} {}", claim.kind.as_str(), subject_search_words(subject)),
        None => claim.kind.as_str().to_owned(),
    }
}

/// Searchable words of a subject: its segments with separators replaced by spaces.
fn subject_search_words(subject: &str) -> String {
    subject.replace(['/', '-'], " ")
}

/// The search-metadata tag that records a claim's subject in the derived index.
#[must_use]
pub fn subject_tag(subject: &str) -> String {
    format!("subject:{subject}")
}

/// Validate a one- or two-level lowercase subject such as `design/visual-style`.
///
/// # Errors
///
/// Returns an error for an empty subject, more than two levels, or a segment outside
/// lowercase ASCII letters, digits and single inner hyphens.
pub fn validate_subject(subject: &str) -> Result<(), RagError> {
    let segments = subject.split('/').collect::<Vec<_>>();
    let valid_segment = |segment: &&str| {
        !segment.is_empty()
            && segment.len() <= MAX_SUBJECT_SEGMENT_BYTES
            && !segment.starts_with('-')
            && !segment.ends_with('-')
            && !segment.contains("--")
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    if segments.is_empty() || segments.len() > 2 || !segments.iter().all(valid_segment) {
        return Err(RagError::InvalidInput(format!(
            "subject must have one or two lowercase segments such as design/visual-style; got `{subject}`"
        )));
    }
    if segments
        .iter()
        .any(|segment| segment.len() >= 24 && segment.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(RagError::InvalidInput(
            "subject contains likely credential material".to_owned(),
        ));
    }
    super::reject_likely_credentials(subject.as_bytes()).map_err(|error| {
        RagError::InvalidInput(format!(
            "subject contains likely credential material: {error}"
        ))
    })
}

fn claim_chunks(claim: &CanonicalClaim) -> Vec<IndexedChunk> {
    split_text_chunks(&claim.normalized_fact)
        .into_iter()
        .enumerate()
        .map(|(ordinal, text)| {
            let material = format!(
                "chunk-v1\0claim\0{}\0{ordinal}\0{}\0{text}",
                claim.claim_id, claim.digest
            );
            IndexedChunk {
                chunk_id: format!("chunk-{}", sha256_digest(material.as_bytes())),
                item_kind: "claim".to_owned(),
                item_id: claim.claim_id.clone(),
                collection_id: claim.collection_id.clone(),
                ordinal,
                title: claim.claim_key.clone(),
                text,
                locator: format!("{}#chunk={ordinal}", claim.locator),
                digest: claim.digest.clone(),
                visibility: claim.visibility,
                language: RagLanguage::Und,
                tags: claim_chunk_tags(claim),
                aliases: claim_chunk_aliases(claim),
                claim_kind: Some(claim.kind),
                assertion_status: Some(claim.status),
                scan_metadata: claim.scan_metadata.clone(),
                revision: claim.revision,
                replacement: claim.replacement.clone(),
            }
        })
        .collect()
}

/// The claim key plus any search aliases (S7), as the searchable alias field.
fn claim_chunk_aliases(claim: &CanonicalClaim) -> String {
    let mut aliases = claim.claim_key.clone();
    for alias in claim.lifetime.iter().flat_map(|lifetime| &lifetime.aliases) {
        aliases.push(' ');
        aliases.push_str(alias);
    }
    aliases
}

fn split_text_chunks(text: &str) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut chunks = Vec::new();
    let mut current = String::new();
    for paragraph in normalized
        .split("\n\n")
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        if paragraph.len() > CHUNK_TARGET_BYTES {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
            }
            chunks.extend(split_oversized_paragraph(paragraph));
            continue;
        }
        let separator_bytes = usize::from(!current.is_empty()) * 2;
        if current.len() + separator_bytes + paragraph.len() > CHUNK_TARGET_BYTES {
            chunks.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(paragraph);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn split_oversized_paragraph(paragraph: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut start = 0_usize;
    while start < paragraph.len() {
        let mut end = (start + CHUNK_TARGET_BYTES).min(paragraph.len());
        while !paragraph.is_char_boundary(end) {
            end -= 1;
        }
        if end < paragraph.len() {
            if let Some(relative) = paragraph[start..end].rfind(char::is_whitespace) {
                if relative > CHUNK_TARGET_BYTES / 2 {
                    end = start + relative;
                }
            }
        }
        let chunk = paragraph[start..end].trim();
        if !chunk.is_empty() {
            chunks.push(chunk.to_owned());
        }
        start = end;
        while start < paragraph.len() {
            let Some(character) = paragraph[start..].chars().next() else {
                break;
            };
            if !character.is_whitespace() {
                break;
            }
            start += character.len_utf8();
        }
    }
    chunks
}

fn verify_projection(
    connection: &Connection,
    manifest: &GenerationManifest,
    registry: &CollectionRegistry,
    chunk_count: usize,
) -> Result<(), RagError> {
    verify_manifest_fast(connection, manifest)?;
    verify_registry_projection(connection, registry)?;
    let indexed_entries: i64 = connection
        .query_row("SELECT COUNT(*) FROM generation_manifest", [], |row| {
            row.get(0)
        })
        .map_err(sqlite_error)?;
    let indexed_chunks: i64 = connection
        .query_row("SELECT COUNT(*) FROM chunks", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    let fts_chunks: i64 = connection
        .query_row("SELECT COUNT(*) FROM chunks_fts", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    let indexed_documents: i64 = connection
        .query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    let fts_documents: i64 = connection
        .query_row("SELECT COUNT(*) FROM documents_fts", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    let expected_entries = sql_i64_usize("entry count", manifest.entry_count)?;
    let expected_chunks = sql_i64_usize("chunk count", chunk_count)?;
    if indexed_entries != expected_entries
        || indexed_chunks != expected_chunks
        || fts_chunks != expected_chunks
        || indexed_documents != fts_documents
    {
        return Err(RagError::RepairRequired(
            "RAG projection count verification failed".to_owned(),
        ));
    }
    Ok(())
}

fn verify_manifest_fast(
    connection: &Connection,
    expected: &GenerationManifest,
) -> Result<(), RagError> {
    if expected.schema_version != RAG_SCHEMA_VERSION {
        return Err(RagError::RepairRequired(
            "expected manifest uses an unsupported schema".to_owned(),
        ));
    }
    let (schema_version, generation, logical_digest, entry_count) = connection
        .query_row(
            "SELECT schema_version, generation, manifest_digest, entry_count FROM meta",
            [],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .map_err(sqlite_error)?;
    let generation = u64::try_from(generation).map_err(|_| {
        RagError::RepairRequired("indexed generation is outside the supported range".to_owned())
    })?;
    let entry_count = usize::try_from(entry_count).map_err(|_| {
        RagError::RepairRequired("indexed entry_count is outside the supported range".to_owned())
    })?;
    if schema_version != expected.schema_version
        || generation != expected.generation
        || logical_digest != expected.logical_digest
        || entry_count != expected.entry_count
    {
        return Err(RagError::RepairRequired(
            "RAG generation manifest is stale or mismatched".to_owned(),
        ));
    }
    verify_relational_integrity(connection)
}

fn verify_serialized_digest(
    sqlite_bytes: &[u8],
    expected: &GenerationManifest,
) -> Result<(), RagError> {
    if sqlite_bytes.is_empty() || sqlite_bytes.len() > MAX_SERIALIZED_INDEX_BYTES {
        return Err(RagError::RepairRequired(
            "RAG index bytes are absent or exceed the supported bound".to_owned(),
        ));
    }
    validate_sha256("manifest sqlite_digest", &expected.sqlite_digest).map_err(|_| {
        RagError::RepairRequired("RAG manifest lacks a valid SQLite payload digest".to_owned())
    })?;
    if sha256_digest(sqlite_bytes) != expected.sqlite_digest {
        return Err(RagError::RepairRequired(
            "RAG SQLite payload differs from its published generation digest".to_owned(),
        ));
    }
    Ok(())
}

fn verify_registry_projection(
    connection: &Connection,
    registry: &CollectionRegistry,
) -> Result<(), RagError> {
    let mut collection_statement = connection
        .prepare(
            "SELECT collection_id, kind, state, source_project_id, default_visibility
             FROM collections ORDER BY collection_id",
        )
        .map_err(sqlite_error)?;
    let indexed_collections = collection_statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(sqlite_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_error)?;
    let expected_collections = registry
        .collections
        .iter()
        .map(|collection| {
            (
                collection.collection_id.clone(),
                collection_kind_str(collection.kind).to_owned(),
                collection_state_str(collection.state).to_owned(),
                collection.source_project_id.clone(),
                collection_visibility_str(collection.default_visibility).to_owned(),
            )
        })
        .collect::<Vec<_>>();
    if indexed_collections != expected_collections {
        return Err(RagError::RepairRequired(
            "indexed collection registry differs from canonical registry".to_owned(),
        ));
    }

    let mut alias_statement = connection
        .prepare(
            "SELECT collection_id, alias, alias_folded
             FROM collection_aliases ORDER BY collection_id, alias_folded",
        )
        .map_err(sqlite_error)?;
    let indexed_aliases = alias_statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(sqlite_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_error)?;
    let mut expected_aliases = registry
        .collections
        .iter()
        .flat_map(|collection| {
            collection.aliases.iter().map(|alias| {
                (
                    collection.collection_id.clone(),
                    alias.clone(),
                    folded_alias(alias),
                )
            })
        })
        .collect::<Vec<_>>();
    expected_aliases
        .sort_by(|left, right| (&left.0, &left.2, &left.1).cmp(&(&right.0, &right.2, &right.1)));
    if indexed_aliases != expected_aliases {
        return Err(RagError::RepairRequired(
            "indexed collection aliases differ from canonical registry".to_owned(),
        ));
    }
    Ok(())
}

fn verify_relational_integrity(connection: &Connection) -> Result<(), RagError> {
    verify_document_relations(connection)?;
    verify_chunk_relations(connection)?;
    verify_indexed_scan_metadata(connection)?;
    let invalid_chunk_kind = relational_violation(
        connection,
        "SELECT EXISTS(
             SELECT 1 FROM chunks
             WHERE item_kind NOT IN ('document', 'claim')
             LIMIT 1
         )",
    )?;
    if invalid_chunk_kind {
        return Err(RagError::RepairRequired(
            "indexed chunk has an unsupported item kind".to_owned(),
        ));
    }
    Ok(())
}

fn verify_document_relations(connection: &Connection) -> Result<(), RagError> {
    let invalid_documents = relational_violation(
        connection,
        "SELECT EXISTS(
                 SELECT 1
                 FROM documents d
                 LEFT JOIN collections c ON c.collection_id = d.collection_id
                 WHERE c.collection_id IS NULL
                    OR d.visibility != c.default_visibility
                    OR d.category != CASE d.kind
                        WHEN 'source' THEN 'source'
                        WHEN 'source-summary' THEN 'source'
                        WHEN 'entity' THEN 'entity'
                        WHEN 'concept' THEN 'concept'
                        WHEN 'comparison' THEN 'comparison'
                        WHEN 'synthesis' THEN 'synthesis'
                        WHEN 'question' THEN 'question'
                        WHEN 'open-question' THEN 'question'
                        WHEN 'decision' THEN 'decision'
                        WHEN 'workflow' THEN 'workflow'
                        ELSE ''
                    END
                 LIMIT 1
             )",
    )?;
    if invalid_documents {
        return Err(RagError::RepairRequired(
            "indexed document visibility, kind, or category violates collection invariants"
                .to_owned(),
        ));
    }
    Ok(())
}

fn verify_chunk_relations(connection: &Connection) -> Result<(), RagError> {
    let invalid_document_chunks = relational_violation(
        connection,
        "SELECT EXISTS(
                 SELECT 1
                 FROM chunks ch
                 LEFT JOIN documents d ON d.document_id = ch.item_id
                 WHERE ch.item_kind = 'document'
                   AND (
                     d.document_id IS NULL
                     OR d.collection_id != ch.collection_id
                     OR d.visibility != ch.visibility
                     OR ch.claim_kind IS NOT NULL
                     OR ch.assertion_status IS NOT NULL
                     OR ch.scan_metadata_json IS NOT NULL
                   )
                 LIMIT 1
             )",
    )?;
    if invalid_document_chunks {
        return Err(RagError::RepairRequired(
            "indexed document chunk metadata diverges from its document".to_owned(),
        ));
    }
    let invalid_claim_chunks = relational_violation(
        connection,
        "SELECT EXISTS(
                 SELECT 1
                 FROM chunks ch
                 LEFT JOIN claims cl ON cl.claim_id = ch.item_id
                 WHERE ch.item_kind = 'claim'
                   AND (
                     cl.claim_id IS NULL
                     OR cl.collection_id != ch.collection_id
                     OR cl.visibility != ch.visibility
                     OR cl.kind != ch.claim_kind
                     OR cl.status != ch.assertion_status
                     OR cl.scan_metadata_json IS NOT ch.scan_metadata_json
                   )
                 LIMIT 1
             )",
    )?;
    if invalid_claim_chunks {
        return Err(RagError::RepairRequired(
            "indexed claim chunk metadata diverges from its claim".to_owned(),
        ));
    }
    Ok(())
}

fn verify_indexed_scan_metadata(connection: &Connection) -> Result<(), RagError> {
    let mut scan_metadata_statement = connection
        .prepare(
            "SELECT scan_metadata_json FROM claims
             WHERE scan_metadata_json IS NOT NULL ORDER BY claim_id",
        )
        .map_err(sqlite_error)?;
    let scan_metadata_rows = scan_metadata_statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite_error)?;
    for row in scan_metadata_rows {
        let encoded = row.map_err(sqlite_error)?;
        let metadata: ScanClaimMetadata = serde_json::from_str(&encoded).map_err(|error| {
            RagError::RepairRequired(format!("invalid indexed scan metadata: {error}"))
        })?;
        validate_scan_metadata(&metadata)?;
    }
    Ok(())
}

fn relational_violation(connection: &Connection, sql: &str) -> Result<bool, RagError> {
    let invalid: i64 = connection
        .query_row(sql, [], |row| row.get(0))
        .map_err(sqlite_error)?;
    Ok(invalid != 0)
}

fn deserialize_connection(sqlite_bytes: &[u8]) -> Result<Connection, RagError> {
    let mut connection = Connection::open_in_memory().map_err(sqlite_error)?;
    connection
        .deserialize_read_exact(
            MAIN_DB,
            Cursor::new(sqlite_bytes),
            sqlite_bytes.len(),
            false,
        )
        .map_err(sqlite_error)?;
    Ok(connection)
}

pub(crate) fn semantic_target_collection(
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
) -> Result<String, RagError> {
    let scope = resolve_scope(registry, request)?;
    if !scope.explicit_target {
        return Err(RagError::InvalidInput(
            "semantic build requires an explicit collection".to_owned(),
        ));
    }
    scope
        .target_collection_id
        .ok_or_else(|| RagError::InvalidInput("semantic collection is absent".to_owned()))
}

fn resolve_scope(
    registry: &CollectionRegistry,
    request: &RetrievalRequest,
) -> Result<ResolvedScope, RagError> {
    let current_collection_id = request
        .current_collection_id
        .as_deref()
        .map(|reference| resolve_collection(registry, reference))
        .transpose()?;
    match &request.scope {
        RetrievalScope::Auto => {
            let target = current_collection_id.clone().and_then(|collection_id| {
                registry
                    .collections
                    .iter()
                    .find(|collection| collection.collection_id == collection_id)
                    .filter(|collection| collection.state == CollectionState::Attached)
                    .map(|collection| collection.collection_id.clone())
            });
            Ok(ResolvedScope {
                target_collection_id: target,
                current_collection_id,
                explicit_target: false,
            })
        }
        RetrievalScope::Global | RetrievalScope::AllVisible => Ok(ResolvedScope {
            target_collection_id: None,
            current_collection_id,
            explicit_target: false,
        }),
        RetrievalScope::Project(project_id) => {
            let collection_id = resolution_to_id(registry.resolve_project(project_id), "project")?;
            Ok(ResolvedScope {
                target_collection_id: Some(collection_id),
                current_collection_id,
                explicit_target: true,
            })
        }
        RetrievalScope::Collection(reference) => Ok(ResolvedScope {
            target_collection_id: Some(resolve_collection(registry, reference)?),
            current_collection_id,
            explicit_target: true,
        }),
    }
}

fn resolve_collection(registry: &CollectionRegistry, reference: &str) -> Result<String, RagError> {
    resolution_to_id(registry.resolve_collection(reference), "collection")
}

fn resolution_to_id(resolution: CollectionResolution, label: &str) -> Result<String, RagError> {
    match resolution {
        CollectionResolution::Resolved(collection_id) => Ok(collection_id),
        CollectionResolution::Unknown => {
            Err(RagError::InvalidInput(format!("unknown {label} scope")))
        }
        CollectionResolution::Ambiguous(ids) => Err(RagError::Conflict(format!(
            "ambiguous {label} scope resolves to {}",
            ids.join(", ")
        ))),
    }
}

fn is_visible(
    candidate: &Candidate,
    collection: &CollectionRecord,
    scope: &ResolvedScope,
    request: &RetrievalRequest,
) -> bool {
    partition_is_visible(
        &candidate.collection_id,
        candidate.visibility,
        collection,
        scope,
        request,
    )
}

fn partition_is_visible(
    collection_id: &str,
    visibility: RagVisibility,
    collection: &CollectionRecord,
    scope: &ResolvedScope,
    request: &RetrievalRequest,
) -> bool {
    if !scope.explicit_target && collection_id == USER_ROOT_COLLECTION_ID {
        return visibility != RagVisibility::Confidential
            || request.confidential_collection_id.as_deref() == Some(USER_ROOT_COLLECTION_ID);
    }
    if !scope.explicit_target && visibility == RagVisibility::Shared {
        return true;
    }
    let Some(target) = &scope.target_collection_id else {
        return false;
    };
    if collection_id != target {
        return false;
    }
    if collection.state == CollectionState::Detached && !scope.explicit_target {
        return false;
    }
    match visibility {
        RagVisibility::Shared | RagVisibility::ProjectPrivate => true,
        RagVisibility::Confidential => {
            request.confidential_collection_id.as_deref() == Some(target.as_str())
        }
    }
}

/// Korean particles and verb or adjective endings removed from a query word (OV170-076 S4a).
///
/// A fixed grammatical list, matched longest first, so `글꼴이` also searches `글꼴` and
/// `선호하는` also searches `선호`. It is deterministic and needs no model or index change.
const KOREAN_ENDINGS: &[&str] = &[
    // Stacked particles, plural and question endings: one removal covers them whole.
    "으로는",
    "으로도",
    "까지도",
    "부터도",
    "에서만",
    "이라도",
    "인가요",
    "하나요",
    "할까요",
    "했나요",
    "되나요",
    "입니까",
    "합니까",
    "하는지",
    "에는",
    "에도",
    "에만",
    "로는",
    "로도",
    "와도",
    "과도",
    "라도",
    "들이",
    "들을",
    "들은",
    "들의",
    "들에",
    "인지",
    "한지",
    "들",
    "했습니다",
    "에서부터",
    "으로부터",
    "해주세요",
    "했었던",
    "하였던",
    "에게서",
    "이라고",
    "이라는",
    "으로서",
    "으로써",
    "에서는",
    "에서도",
    "에게는",
    "까지는",
    "부터는",
    "합니다",
    "입니다",
    "이에요",
    "이었던",
    "이랑",
    "에서",
    "에게",
    "한테",
    "까지",
    "부터",
    "처럼",
    "보다",
    "으로",
    "이나",
    "이든",
    "라고",
    "라는",
    "과는",
    "와는",
    "해줘",
    "해요",
    "했던",
    "했어",
    "하는",
    "하고",
    "해서",
    "하면",
    "하게",
    "하던",
    "하지",
    "하다",
    "되는",
    "되어",
    "되면",
    "이야",
    "이다",
    "였던",
    "은",
    "는",
    "이",
    "가",
    "을",
    "를",
    "의",
    "에",
    "와",
    "과",
    "로",
    "도",
    "만",
    "랑",
    "할",
    "한",
    "해",
    "된",
    "인",
    "야",
    "요",
];

fn is_hangul(character: char) -> bool {
    ('\u{ac00}'..='\u{d7a3}').contains(&character)
}

/// The stem of a Korean query word with one particle or ending removed, when at least two
/// characters remain; `None` for any other word.
pub(crate) fn korean_stem(token: &str) -> Option<String> {
    if !token.chars().last().is_some_and(is_hangul) {
        return None;
    }
    let ending = KOREAN_ENDINGS
        .iter()
        .filter(|ending| token.ends_with(**ending))
        .max_by_key(|ending| ending.chars().count())?;
    let stem = &token[..token.len() - ending.len()];
    (stem.chars().count() >= 2).then(|| stem.to_owned())
}

/// Words too common in requests to show that a fact is related (OV170-076 S4b).
/// A closed list of grammar and request words chosen without looking at the fixture, so the
/// list is never tuned to particular benchmark questions.
pub(crate) const RELEVANCE_STOPWORDS: &[&str] = &[
    "at",
    "by",
    "from",
    "as",
    "if",
    "not",
    "no",
    "but",
    "so",
    "was",
    "were",
    "has",
    "have",
    "had",
    "will",
    "would",
    "could",
    "there",
    "their",
    "they",
    "them",
    "us",
    "about",
    "into",
    "than",
    "then",
    "all",
    "any",
    "some",
    "please",
    "이거",
    "그거",
    "이것",
    "그것",
    "무슨",
    "어떤",
    "어느",
    "몇",
    "왜",
    "누가",
    "좀",
    "대해",
    "관련",
    "위해",
    "싶어",
    "알려줘",
    "해야",
    "a",
    "an",
    "and",
    "are",
    "be",
    "can",
    "do",
    "does",
    "for",
    "how",
    "i",
    "in",
    "is",
    "it",
    "me",
    "my",
    "of",
    "on",
    "or",
    "our",
    "should",
    "the",
    "this",
    "that",
    "to",
    "we",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "with",
    "you",
    "your",
    "내가",
    "나는",
    "제가",
    "우리",
    "뭐야",
    "뭐였지",
    "무엇",
    "어떻게",
    "어디",
    "언제",
    "알려",
    "줘",
    "해줘",
    "주세요",
];

/// Whether a query word also matches longer stored words, as in the full-text query.
fn prefix_eligible(token: &str) -> bool {
    if token.is_ascii() {
        token.len() >= 4
    } else {
        token.chars().count() >= 2
    }
}

/// Meaningful query words, each with its Korean stem when one exists.
fn query_word_groups(query: &str, expansions: &[String]) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<String>> = Vec::new();
    for value in std::iter::once(query).chain(expansions.iter().map(String::as_str)) {
        for token in search_tokens(value) {
            if groups.iter().any(|group| group[0] == token) {
                continue;
            }
            let mut group = vec![token.clone()];
            group.extend(korean_stem(&token));
            // A word whose form or stem is a grammar or request word carries no topic.
            if group
                .iter()
                .any(|form| RELEVANCE_STOPWORDS.contains(&form.as_str()))
            {
                continue;
            }
            groups.push(group);
        }
    }
    groups
}

/// Distinct query word groups found in a candidate's title, text or aliases.
fn matched_word_count(groups: &[Vec<String>], candidate: &Candidate) -> usize {
    let words = search_tokens(&format!(
        "{} {} {}",
        candidate.title, candidate.text, candidate.aliases
    ));
    groups
        .iter()
        .filter(|group| {
            group.iter().any(|form| {
                words.iter().any(|word| {
                    if prefix_eligible(form) {
                        word.starts_with(form.as_str())
                    } else {
                        word == form
                    }
                })
            })
        })
        .count()
}

fn build_fts_query(query: &str, expansions: &[String]) -> Result<String, RagError> {
    let mut tokens = Vec::new();
    for value in std::iter::once(query).chain(expansions.iter().map(String::as_str)) {
        for token in search_tokens(value) {
            // The stem joins the word itself: every earlier match stays, but ranks may move.
            let stem = korean_stem(&token);
            for candidate in std::iter::once(token).chain(stem) {
                if !tokens.contains(&candidate) {
                    tokens.push(candidate);
                }
            }
        }
    }
    if tokens.is_empty() {
        return Err(RagError::InvalidInput(
            "retrieval query must contain searchable Unicode text".to_owned(),
        ));
    }
    // A non-ASCII token of two or more characters also matches longer stored words, so a
    // Korean stem finds its particle forms (`남색` finds `남색과`). An ASCII token needs four
    // or more characters (`font` finds `fonts`), so short English words such as `do` or `is`
    // stay exact and do not pull in unrelated documents.
    Ok(tokens
        .into_iter()
        .map(|token| {
            let quoted = format!("\"{}\"", token.replace('"', "\"\""));
            let prefix = if token.is_ascii() {
                token.len() >= 4
            } else {
                token.chars().count() >= 2
            };
            if prefix {
                format!("{quoted}*")
            } else {
                quoted
            }
        })
        .collect::<Vec<_>>()
        .join(" OR "))
}

fn build_wiki_fts_query(query: &str) -> Result<String, RagError> {
    let tokens = search_tokens(query);
    if tokens.is_empty() {
        return Err(RagError::InvalidInput(
            "Wiki page query must contain searchable Unicode text".to_owned(),
        ));
    }
    Ok(tokens
        .into_iter()
        .map(|token| format!("\"{}\"", token.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND "))
}

pub(crate) fn search_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for character in value.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() || character == '_' {
            current.push(character);
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Maximum claims returned with one subject group's first hit.
const MAX_SUBJECT_GROUP: usize = 16;
/// Maximum indexed chunks inspected for one subject group before visibility filtering.
const MAX_SUBJECT_GROUP_SCAN: usize = 512;

fn claim_subject(connection: &Connection, claim_id: &str) -> Result<Option<String>, RagError> {
    let tag = connection
        .query_row(
            "SELECT tag FROM tags WHERE item_kind = 'claim' AND item_id = ?1 AND tag LIKE 'subject:%' ORDER BY tag LIMIT 1",
            [claim_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sqlite_error)?;
    Ok(tag.and_then(|tag| tag.strip_prefix("subject:").map(str::to_owned)))
}

fn subject_group_candidates(
    connection: &Connection,
    collection_id: &str,
    subject: &str,
) -> Result<Vec<Candidate>, RagError> {
    let mut statement = connection
        .prepare(
            "SELECT c.chunk_id, c.item_kind, c.item_id, c.collection_id, c.title, c.text, c.locator, c.digest, c.visibility, c.language, c.tags, c.aliases, c.claim_kind, c.assertion_status, c.scan_metadata_json, c.replacement, 0.0 AS rank
             FROM chunks c
             JOIN tags t ON t.item_kind = 'claim' AND t.item_id = c.item_id
             WHERE c.item_kind = 'claim'
               AND c.collection_id = ?1
               AND t.tag = ?2
               AND c.replacement IS NULL
             ORDER BY c.revision DESC, c.title ASC, c.item_id ASC, c.ordinal ASC
             LIMIT ?3",
        )
        .map_err(sqlite_error)?;
    let rows = statement
        .query_map(
            params![
                collection_id,
                subject_tag(subject),
                sql_i64_usize("subject group scan limit", MAX_SUBJECT_GROUP_SCAN)?
            ],
            candidate_from_row,
        )
        .map_err(sqlite_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sqlite_error)
}

fn candidate_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Candidate> {
    let claim_kind = row
        .get::<_, Option<String>>(12)?
        .map(|value| ClaimKind::parse(&value))
        .transpose()
        .map_err(to_sqlite_conversion_error)?;
    let assertion_status = row
        .get::<_, Option<String>>(13)?
        .map(|value| AssertionStatus::parse(&value))
        .transpose()
        .map_err(to_sqlite_conversion_error)?;
    let visibility =
        RagVisibility::parse(&row.get::<_, String>(8)?).map_err(to_sqlite_conversion_error)?;
    let language =
        RagLanguage::parse(&row.get::<_, String>(9)?).map_err(to_sqlite_conversion_error)?;
    let scan_metadata = row
        .get::<_, Option<String>>(14)?
        .map(|value| {
            serde_json::from_str::<ScanClaimMetadata>(&value).map_err(|error| {
                RagError::RepairRequired(format!("invalid indexed scan metadata: {error}"))
            })
        })
        .transpose()
        .map_err(to_sqlite_conversion_error)?;
    Ok(Candidate {
        chunk_id: row.get(0)?,
        item_kind: row.get(1)?,
        item_id: row.get(2)?,
        collection_id: row.get(3)?,
        title: row.get(4)?,
        text: row.get(5)?,
        locator: row.get(6)?,
        digest: row.get(7)?,
        visibility,
        language,
        tags: row.get(10)?,
        aliases: row.get(11)?,
        claim_kind,
        assertion_status,
        scan_metadata,
        replacement: row.get(15)?,
        rank: row.get(16)?,
    })
}

fn wiki_page_candidate_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WikiPageCandidate> {
    let visibility =
        RagVisibility::parse(&row.get::<_, String>(8)?).map_err(to_sqlite_conversion_error)?;
    Ok(WikiPageCandidate {
        document_id: row.get(0)?,
        collection_id: row.get(1)?,
        source_project_id: row.get(2)?,
        kind: row.get(3)?,
        category: row.get(4)?,
        summary: row.get(5)?,
        locator: row.get(6)?,
        digest: row.get(7)?,
        visibility,
        rank: row.get(9)?,
    })
}

/// Meaningful query words a preference must share before it gets its ranking bonus (S6).
const PREFERENCE_BONUS_MIN_WORDS: usize = 2;

/// Revision of each claim candidate, by claim ID; other items are absent.
fn claim_revisions(
    connection: &Connection,
    candidates: &[Candidate],
) -> Result<BTreeMap<String, i64>, RagError> {
    let mut statement = connection
        .prepare("SELECT revision FROM claims WHERE claim_id = ?1")
        .map_err(sqlite_error)?;
    let mut revisions = BTreeMap::new();
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.item_kind == "claim")
    {
        if revisions.contains_key(&candidate.item_id) {
            continue;
        }
        let revision = statement
            .query_row([&candidate.item_id], |row| row.get::<_, i64>(0))
            .optional()
            .map_err(sqlite_error)?;
        if let Some(revision) = revision {
            revisions.insert(candidate.item_id.clone(), revision);
        }
    }
    Ok(revisions)
}

/// Ordering inputs that do not live on a candidate row.
struct RankContext<'a> {
    folded_query: &'a str,
    revisions: &'a BTreeMap<String, i64>,
    relevant: &'a BTreeMap<String, bool>,
}

impl RankContext<'_> {
    fn boost(&self, candidate: &Candidate) -> u8 {
        let relevant = self
            .relevant
            .get(&candidate.chunk_id)
            .copied()
            .unwrap_or(false);
        candidate_boost(candidate, self.folded_query, relevant)
    }

    fn score(&self, candidate: &Candidate) -> f64 {
        f64::from(self.boost(candidate)) * 1000.0 - candidate.rank
    }

    fn compare(&self, left: &Candidate, right: &Candidate) -> Ordering {
        let revision = |candidate: &Candidate| self.revisions.get(&candidate.item_id).copied();
        self.boost(right)
            .cmp(&self.boost(left))
            .then_with(|| {
                left.rank
                    .partial_cmp(&right.rank)
                    .unwrap_or(Ordering::Equal)
            })
            .then_with(|| weak_status(left).cmp(&weak_status(right)))
            .then_with(|| revision(right).cmp(&revision(left)))
            .then_with(|| left.chunk_id.cmp(&right.chunk_id))
    }
}

/// Conflicted or inferred claims yield to others at equal relevance (S6).
fn weak_status(candidate: &Candidate) -> bool {
    matches!(
        candidate.assertion_status,
        Some(AssertionStatus::Conflicted | AssertionStatus::Inferred)
    )
}

/// Keep only the newest of near-duplicate claims in the same collection (S6). Order is kept;
/// a dropped claim never displaces another. Facts with different numbers or negation are not
/// duplicates and both stay.
fn collapse_near_duplicates(
    candidates: Vec<Candidate>,
    revisions: &BTreeMap<String, i64>,
) -> (Vec<Candidate>, Vec<String>) {
    let revision = |candidate: &Candidate| revisions.get(&candidate.item_id).copied().unwrap_or(0);
    let words = candidates
        .iter()
        .map(|candidate| crate::rule_gate::word_set(&candidate.text))
        .collect::<Vec<_>>();
    let dropped = candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.item_kind == "claim")
        .filter(|(index, candidate)| {
            candidates.iter().enumerate().any(|(other_index, other)| {
                other_index != *index
                    && other.item_kind == "claim"
                    && other.item_id != candidate.item_id
                    && other.collection_id == candidate.collection_id
                    && (revision(other), std::cmp::Reverse(other_index))
                        > (revision(candidate), std::cmp::Reverse(*index))
                    && crate::rule_gate::near_duplicate_words(
                        &words[other_index],
                        &other.text,
                        &words[*index],
                        &candidate.text,
                    )
            })
        })
        .map(|(index, _)| index)
        .collect::<BTreeSet<_>>();
    let mut collapsed = Vec::new();
    let kept = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            if dropped.contains(&index) {
                collapsed.push(candidate.item_id);
                None
            } else {
                Some(candidate)
            }
        })
        .collect();
    collapsed.sort();
    collapsed.dedup();
    (kept, collapsed)
}

fn candidate_boost(candidate: &Candidate, folded_query: &str, relevant: bool) -> u8 {
    if candidate
        .aliases
        .split_whitespace()
        .any(|alias| folded_alias(alias) == folded_query)
    {
        3
    } else if candidate
        .tags
        .split_whitespace()
        .any(|tag| folded_alias(tag) == folded_query)
    {
        2
    } else {
        u8::from(relevant && candidate.claim_kind == Some(ClaimKind::Preference))
    }
}

fn matched_field(candidate: &Candidate, folded_query: &str) -> String {
    if candidate
        .aliases
        .split_whitespace()
        .any(|alias| folded_alias(alias) == folded_query)
    {
        "alias".to_owned()
    } else if candidate
        .tags
        .split_whitespace()
        .any(|tag| folded_alias(tag) == folded_query)
    {
        "tag".to_owned()
    } else if folded_alias(&candidate.title).contains(folded_query) {
        "title".to_owned()
    } else {
        "text".to_owned()
    }
}

fn load_sources(
    connection: &Connection,
    item_kind: &str,
    item_id: &str,
) -> Result<Vec<String>, RagError> {
    let mut statement = connection
        .prepare(
            "SELECT locator FROM sources WHERE item_kind = ?1 AND item_id = ?2 ORDER BY locator",
        )
        .map_err(sqlite_error)?;
    let rows = statement
        .query_map(params![item_kind, item_id], |row| row.get(0))
        .map_err(sqlite_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_error)
}

fn load_item_values(
    connection: &Connection,
    table: &str,
    column: &str,
    item_kind: &str,
    item_id: &str,
) -> Result<Vec<String>, RagError> {
    let sql = format!(
        "SELECT {column} FROM {table} WHERE item_kind = ?1 AND item_id = ?2 ORDER BY {column}"
    );
    let mut statement = connection.prepare(&sql).map_err(sqlite_error)?;
    let rows = statement
        .query_map(params![item_kind, item_id], |row| row.get(0))
        .map_err(sqlite_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_error)
}

pub(crate) fn validate_document(
    document: &CanonicalDocument,
    collection_ids: &BTreeSet<&str>,
) -> Result<(), RagError> {
    validate_stable_id("document_id", &document.document_id, "document-")?;
    if !collection_ids.contains(document.collection_id.as_str()) {
        return Err(RagError::InvalidInput(format!(
            "document `{}` references unknown collection `{}`",
            document.document_id, document.collection_id
        )));
    }
    validate_locator(&document.locator)?;
    validate_bounded_text("document title", &document.title, 1024)?;
    let category = canonical_wiki_category(&document.kind)?;
    if document.category != category {
        return Err(RagError::InvalidInput(format!(
            "document `{}` category does not match kind",
            document.document_id
        )));
    }
    if document.body.trim().is_empty() || document.body.len() > MAX_DOCUMENT_BYTES {
        return Err(RagError::InvalidInput(format!(
            "document `{}` body is empty or exceeds {MAX_DOCUMENT_BYTES} bytes",
            document.document_id
        )));
    }
    if document.revision == 0 {
        return Err(RagError::InvalidInput(format!(
            "document `{}` revision must be greater than zero",
            document.document_id
        )));
    }
    validate_sha256("document digest", &document.digest)?;
    if document.digest != document_digest(document) {
        return Err(RagError::InvalidInput(format!(
            "document `{}` digest does not match canonical content",
            document.document_id
        )));
    }
    validate_values("tag", &document.tags, 256)?;
    validate_values("alias", &document.aliases, 256)?;
    validate_values("link", &document.links, 2048)?;
    validate_values("source", &document.sources, 2048)?;
    if let Some(replacement) = &document.replacement {
        validate_bounded_text("document replacement", replacement, 2048)?;
    }
    Ok(())
}

fn is_plain_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
        && (1..=12).contains(&value[5..7].parse::<u8>().unwrap_or(0))
        && (1..=31).contains(&value[8..10].parse::<u8>().unwrap_or(0))
}

/// Validate S7 lifetime metadata: plain dates, bounded distinct aliases, a record time.
///
/// # Errors
///
/// Returns an error for a malformed date, too many aliases, or a duplicate or empty alias.
pub fn validate_lifetime(lifetime: &ClaimLifetime) -> Result<(), RagError> {
    for (name, value) in [
        ("review_after", &lifetime.review_after),
        ("expires_at", &lifetime.expires_at),
    ] {
        if let Some(value) = value {
            if !is_plain_date(value) {
                return Err(RagError::InvalidInput(format!(
                    "{name} must be a date such as 2026-12-31"
                )));
            }
        }
    }
    if let Some(recorded) = &lifetime.recorded_at {
        validate_bounded_text("recorded_at", recorded, 64)?;
    }
    if let Some(reconfirmed) = &lifetime.reconfirmed_at {
        validate_bounded_text("reconfirmed_at", reconfirmed, 64)?;
    }
    if let Some(deprecated) = &lifetime.deprecated {
        validate_bounded_text("deprecated.at", &deprecated.at, 64)?;
        validate_bounded_text("deprecated.reason", &deprecated.reason, 300)?;
        if deprecated.reason.trim().is_empty() {
            return Err(RagError::InvalidInput(
                "a deprecation needs a reason".to_owned(),
            ));
        }
        if let Some(replaced_by) = &deprecated.replaced_by {
            validate_stable_id("deprecated.replaced_by", replaced_by, "claim-")?;
        }
    }
    if lifetime.aliases.len() > MAX_CLAIM_ALIASES {
        return Err(RagError::InvalidInput(format!(
            "a fact takes at most {MAX_CLAIM_ALIASES} search aliases; keep only widely used synonyms"
        )));
    }
    let mut seen = BTreeSet::new();
    for alias in &lifetime.aliases {
        if alias.trim().is_empty()
            || alias.trim() != alias
            || alias.chars().count() > 40
            || alias.chars().any(char::is_control)
            || !seen.insert(alias.to_lowercase())
        {
            return Err(RagError::InvalidInput(
                "each alias must be distinct, trimmed and at most 40 characters".to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_claim(claim: &CanonicalClaim) -> Result<(), RagError> {
    validate_stable_id("claim_id", &claim.claim_id, "claim-")?;
    validate_bounded_text("claim_key", &claim.claim_key, 256)?;
    validate_bounded_text("claim collection_id", &claim.collection_id, 256)?;
    validate_locator(&claim.locator)?;
    if claim.normalized_fact.trim().is_empty()
        || claim.normalized_fact.trim() != claim.normalized_fact
        || claim.normalized_fact.len() > MAX_FACT_BYTES
        || claim.normalized_fact.chars().any(char::is_control)
    {
        return Err(RagError::InvalidInput(
            "normalized_fact must be bounded, trimmed, non-empty single-line text".to_owned(),
        ));
    }
    if claim.revision == 0 {
        return Err(RagError::InvalidInput(
            "claim revision must be greater than zero".to_owned(),
        ));
    }
    if let Some(subject) = &claim.subject {
        validate_subject(subject)?;
    }
    if let Some(lifetime) = &claim.lifetime {
        validate_lifetime(lifetime)?;
    }
    validate_provenance(&claim.provenance)?;
    if let Some(metadata) = &claim.scan_metadata {
        validate_scan_metadata(metadata)?;
        let scan_owned = claim.claim_key == format!("scan.{}", metadata.review_id);
        let derived_shared = claim.collection_id == USER_ROOT_COLLECTION_ID
            && claim.claim_key.starts_with("promoted.")
            && claim.provenance.source_kind == RememberSourceKind::ReviewedArtifact;
        if !scan_owned && !derived_shared {
            return Err(RagError::InvalidInput(
                "scan claim key does not match its review identifier".to_owned(),
            ));
        }
        if metadata.review_status == ScanReviewStatus::SourceInvalidated
            && claim.status != AssertionStatus::Superseded
        {
            return Err(RagError::InvalidInput(
                "source-invalidated scan metadata requires a superseded claim".to_owned(),
            ));
        }
    } else if claim.claim_key.starts_with("scan.") {
        return Err(RagError::InvalidInput(
            "scan-owned claims require typed scan metadata".to_owned(),
        ));
    }
    validate_values("claim source", &claim.sources, 2048)?;
    validate_values("superseded claim", &claim.supersedes, 256)?;
    if let Some(replacement) = &claim.replacement {
        validate_stable_id("claim replacement", replacement, "claim-")?;
    }
    if claim.status == AssertionStatus::Superseded
        && claim.replacement.is_none()
        && !is_reviewed_source_invalidation(claim)
    {
        return Err(RagError::InvalidInput(
            "a superseded claim requires a replacement or reviewed source invalidation".to_owned(),
        ));
    }
    validate_optional_timestamp("observed_at", claim.observed_at.as_deref())?;
    validate_optional_timestamp("verified_at", claim.verified_at.as_deref())?;
    validate_sha256("claim digest", &claim.digest)?;
    if claim.digest != claim_digest(claim) {
        return Err(RagError::InvalidInput(format!(
            "claim `{}` digest does not match canonical content",
            claim.claim_id
        )));
    }
    super::reject_likely_credentials(claim.normalized_fact.as_bytes())
        .map_err(|error| RagError::InvalidInput(error.to_string()))?;
    super::reject_likely_credentials(claim.provenance.summary.as_bytes())
        .map_err(|error| RagError::InvalidInput(error.to_string()))?;
    Ok(())
}

fn validate_scan_metadata(metadata: &ScanClaimMetadata) -> Result<(), RagError> {
    validate_bounded_text("scan review_id", &metadata.review_id, 96)?;
    if !metadata
        .review_id
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || metadata.review_id.starts_with('-')
        || metadata.review_id.ends_with('-')
    {
        return Err(RagError::InvalidInput(
            "scan review_id must be bounded lowercase ASCII".to_owned(),
        ));
    }
    for (label, value, limit) in [
        ("scan version", metadata.version.as_deref(), 128_usize),
        (
            "scan source_revision",
            metadata.source_revision.as_deref(),
            256_usize,
        ),
        (
            "scan applicability",
            metadata.applicability.as_deref(),
            400_usize,
        ),
    ] {
        if let Some(value) = value {
            validate_bounded_text(label, value, limit)?;
        }
    }
    if metadata.evidence.is_empty() || metadata.evidence.len() > 16 {
        return Err(RagError::InvalidInput(
            "scan metadata requires one through sixteen evidence bindings".to_owned(),
        ));
    }
    let mut evidence_locators = BTreeSet::new();
    for evidence in &metadata.evidence {
        validate_locator(&evidence.locator)?;
        validate_sha256("scan evidence digest", &evidence.content_digest)?;
        if !evidence_locators.insert(evidence.locator.as_str()) {
            return Err(RagError::InvalidInput(
                "scan metadata evidence locators must be unique".to_owned(),
            ));
        }
    }
    match (
        metadata.global_promotion_candidate,
        metadata.promotion_status,
    ) {
        (false, ScanPromotionStatus::NotCandidate)
        | (
            true,
            ScanPromotionStatus::PendingReview
            | ScanPromotionStatus::Promoted
            | ScanPromotionStatus::Rejected,
        ) => Ok(()),
        _ => Err(RagError::InvalidInput(
            "scan promotion status conflicts with candidate selection".to_owned(),
        )),
    }
}

fn is_reviewed_source_invalidation(claim: &CanonicalClaim) -> bool {
    let scan_owned = claim.claim_key.starts_with("scan.")
        && claim
            .provenance
            .summary
            .starts_with("Source-invalidated scan claim `")
        && claim.provenance.locator.strip_prefix("scan-inventory:")
            == Some(claim.provenance.digest.as_str());
    let derived_shared = claim.collection_id == USER_ROOT_COLLECTION_ID
        && claim.claim_key.starts_with("promoted.")
        && claim
            .scan_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.review_status == ScanReviewStatus::SourceInvalidated);
    claim.provenance.source_kind == RememberSourceKind::ReviewedArtifact
        && (scan_owned || derived_shared)
}

fn validate_remember_request(request: &RememberRequest, revision: u64) -> Result<(), RagError> {
    if revision == 0 {
        return Err(RagError::InvalidInput(
            "remember revision must be greater than zero".to_owned(),
        ));
    }
    validate_bounded_text("remember collection_id", &request.collection_id, 256)?;
    validate_bounded_text("claim_key", &request.claim_key, 256)?;
    if let Some(claim_id) = &request.claim_id {
        validate_stable_id("claim_id", claim_id, "claim-")?;
    }
    validate_locator(&request.locator)?;
    if request.status == AssertionStatus::Superseded {
        return Err(RagError::InvalidInput(
            "new remember claims cannot start as superseded".to_owned(),
        ));
    }
    validate_provenance(&request.provenance)?;
    validate_values("remember source", &request.sources, 2048)?;
    validate_values("remember supersedes", &request.supersedes, 256)?;
    if let Some(expected) = &request.expected_active_digest {
        validate_sha256("expected_active_digest", expected)?;
    }
    validate_optional_timestamp("observed_at", request.observed_at.as_deref())?;
    validate_optional_timestamp("verified_at", request.verified_at.as_deref())?;
    super::reject_likely_credentials(request.normalized_fact.as_bytes()).map_err(|error| {
        RagError::InvalidInput(format!(
            "normalized_fact contains likely credential material: {error}"
        ))
    })?;
    super::reject_likely_credentials(request.provenance.summary.as_bytes()).map_err(|error| {
        RagError::InvalidInput(format!(
            "provenance.summary contains likely credential material: {error}"
        ))
    })?;
    if let Some(subject) = &request.subject {
        validate_subject(subject)?;
    }
    Ok(())
}

fn validate_provenance(provenance: &ClaimProvenance) -> Result<(), RagError> {
    validate_bounded_text("provenance summary", &provenance.summary, 2048)?;
    if provenance.summary.contains('\n') || provenance.summary.contains('\r') {
        return Err(RagError::InvalidInput(
            "provenance summary must be a bounded summary, not raw multi-line output".to_owned(),
        ));
    }
    validate_bounded_text("provenance locator", &provenance.locator, 2048)?;
    validate_sha256("provenance digest", &provenance.digest)
}

pub(crate) fn validate_retrieval_request(request: &RetrievalRequest) -> Result<(), RagError> {
    validate_bounded_text("query", &request.query, MAX_QUERY_BYTES)?;
    if request.query_expansions.len() > MAX_EXPANSIONS {
        return Err(RagError::InvalidInput(format!(
            "query_expansions exceeds {MAX_EXPANSIONS} entries"
        )));
    }
    validate_values(
        "query expansion",
        &request.query_expansions,
        MAX_QUERY_BYTES,
    )?;
    if request.top_k == 0 || request.top_k > MAX_TOP_K {
        return Err(RagError::InvalidInput(format!(
            "top_k must be between 1 and {MAX_TOP_K}"
        )));
    }
    if request.byte_budget == 0 || request.byte_budget > MAX_BYTE_BUDGET {
        return Err(RagError::InvalidInput(format!(
            "byte_budget must be between 1 and {MAX_BYTE_BUDGET}"
        )));
    }
    if let Some(current) = &request.current_collection_id {
        validate_bounded_text("current_collection_id", current, 256)?;
    }
    if let Some(confidential) = &request.confidential_collection_id {
        validate_bounded_text("confidential_collection_id", confidential, 256)?;
    }
    Ok(())
}

fn validate_locator(locator: &str) -> Result<(), RagError> {
    validate_bounded_text("canonical locator", locator, 2048)?;
    if locator.starts_with('/')
        || locator.starts_with('\\')
        || locator.contains('\\')
        || locator.split('/').any(|component| component == "..")
        || locator.get(1..2) == Some(":")
    {
        return Err(RagError::InvalidInput(
            "canonical locator must be a portable relative logical path".to_owned(),
        ));
    }
    Ok(())
}

fn validate_stable_id(label: &str, value: &str, prefix: &str) -> Result<(), RagError> {
    let Some(digest) = value.strip_prefix(prefix) else {
        return Err(RagError::InvalidInput(format!(
            "{label} must use the `{prefix}` SHA-256 form"
        )));
    };
    validate_raw_sha256(label, digest)
}

fn validate_sha256(label: &str, value: &str) -> Result<(), RagError> {
    let Some(digest) = value.strip_prefix("sha256:") else {
        return Err(RagError::InvalidInput(format!(
            "{label} must use the `sha256:` digest form"
        )));
    };
    validate_raw_sha256(label, digest)
}

fn validate_raw_sha256(label: &str, digest: &str) -> Result<(), RagError> {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(RagError::InvalidInput(format!(
            "{label} must use the `sha256:` digest form"
        )));
    }
    Ok(())
}

fn raw_digest(value: &str) -> &str {
    value
        .strip_prefix("sha256:")
        .expect("hive-core SHA-256 digests use the sha256 prefix")
}

fn validate_values(label: &str, values: &[String], max_bytes: usize) -> Result<(), RagError> {
    for value in values {
        validate_bounded_text(label, value, max_bytes)?;
    }
    Ok(())
}

fn validate_bounded_text(label: &str, value: &str, max_bytes: usize) -> Result<(), RagError> {
    if value.trim().is_empty()
        || value.trim() != value
        || value.len() > max_bytes
        || value.chars().any(|character| character == '\0')
    {
        return Err(RagError::InvalidInput(format!(
            "{label} must be bounded, trimmed, non-empty text"
        )));
    }
    Ok(())
}

fn validate_optional_timestamp(label: &str, value: Option<&str>) -> Result<(), RagError> {
    if let Some(value) = value {
        super::validate_timestamp(value)
            .map_err(|error| RagError::InvalidInput(format!("invalid {label}: {error}")))?;
    }
    Ok(())
}

fn sql_i64(label: &str, value: u64) -> Result<i64, RagError> {
    i64::try_from(value)
        .map_err(|_| RagError::InvalidInput(format!("{label} exceeds the SQLite integer range")))
}

fn sql_i64_usize(label: &str, value: usize) -> Result<i64, RagError> {
    i64::try_from(value)
        .map_err(|_| RagError::InvalidInput(format!("{label} exceeds the SQLite integer range")))
}

fn sorted_unique(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values.dedup();
    values
}

fn truncate_utf8(value: &str, max_bytes: usize) -> (String, bool) {
    if value.len() <= max_bytes {
        return (value.to_owned(), false);
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_owned(), true)
}

const fn collection_kind_str(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::UserRoot => "user-root",
        CollectionKind::RegisteredProject => "registered-project",
        CollectionKind::Directory => "directory",
        CollectionKind::Imported => "imported",
    }
}

const fn collection_state_str(state: CollectionState) -> &'static str {
    match state {
        CollectionState::Attached => "attached",
        CollectionState::Detached => "detached",
    }
}

const fn collection_visibility_str(visibility: CollectionVisibility) -> &'static str {
    match visibility {
        CollectionVisibility::Shared => "shared",
        CollectionVisibility::ProjectPrivate => "project-private",
        CollectionVisibility::Confidential => "confidential",
    }
}

#[allow(clippy::needless_pass_by_value)]
fn sqlite_error(error: rusqlite::Error) -> RagError {
    RagError::Sqlite(error.to_string())
}

fn to_sqlite_conversion_error(error: RagError) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::{derive_collection_id, CollectionRegistry, COLLECTION_SCHEMA_VERSION};

    fn digest(value: &str) -> String {
        sha256_digest(value.as_bytes())
    }

    fn literal_fusion_fixture() -> (RetrievalRequest, RetrievalResult, RetrievalResult) {
        let request = RetrievalRequest {
            scope: RetrievalScope::Global,
            current_collection_id: None,
            query: "never write secrets".to_owned(),
            query_expansions: Vec::new(),
            top_k: 3,
            byte_budget: 4096,
            confidential_collection_id: None,
        };
        let hit = |name: &str, text: &str, score| RetrievalHit {
            source_freshness: None,
            chunk_id: name.to_owned(),
            collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
            item_id: name.to_owned(),
            item_kind: "document".to_owned(),
            locator: format!("{name}.md"),
            title: name.to_owned(),
            text: text.to_owned(),
            digest: digest(name),
            visibility: RagVisibility::Shared,
            language: RagLanguage::En,
            claim_kind: None,
            assertion_status: None,
            scan_metadata: None,
            subject: None,
            subject_truncated: false,
            score,
            matched_field: "text".to_owned(),
            sources: vec!["reviewed-test".to_owned()],
            replacement: None,
            untrusted_content: true,
        };
        let first = hit("first", "Preserve the original leading result.", 10.0);
        let second = hit("second", "The claim says: never write secrets.", 1.0);
        let extra = hit("extra", "Related private storage guidance.", 1.0);
        let lexical = RetrievalResult {
            generation: 1,
            manifest_digest: digest("generation"),
            returned_bytes: first.text.len() + second.text.len(),
            insufficient_budget: false,
            stale_hits_dropped: 0,
            hits: vec![first.clone(), second],
            collapsed_claim_ids: Vec::new(),
        };
        let mut low = first;
        low.score = 0.0;
        let semantic = RetrievalResult {
            generation: 1,
            manifest_digest: lexical.manifest_digest.clone(),
            returned_bytes: extra.text.len() + low.text.len(),
            insufficient_budget: false,
            stale_hits_dropped: 0,
            hits: vec![extra, low],
            collapsed_claim_ids: Vec::new(),
        };
        (request, lexical, semantic)
    }

    #[test]
    fn literal_lookup_boundaries_do_not_promote_generic_concepts_or_identifier_prefixes() {
        for (query, text, expected) in [
            ("2.4.8-beta.3", "Version 2.4.8-beta.3.", true),
            ("2.4.8-beta.3", "Version 2.4.8-beta.30", false),
            ("2.4.8", "Version 2.4.8-beta.3", false),
            ("42", "value 420", false),
            ("42", "-42", false),
            ("42", "+42", false),
            ("42", "−42", false),
            ("42", ".42", false),
            ("42", "42/100", false),
            ("42", "42%", false),
            ("-42", "value -42.", true),
            ("path/to", "path/to/deeper", false),
            ("path/to", "/path/to", false),
            ("path/to", "(path/to)", true),
            ("42", "value 42.", true),
            ("semantic search", "semantic search", false),
            ("memory", "memory", false),
            ("\"semantic search\"", "semantic search", true),
            (
                "never write secrets",
                "We do not agree: never write secrets.",
                true,
            ),
            ("never write secrets", "never write secretstuff", false),
            ("원문을 그대로 보존", "원문을 그대로\n보존", true),
            ("", "anything", false),
        ] {
            assert_eq!(
                literal_query_matches(query, false, &[text]),
                expected,
                "{query} / {text}"
            );
        }
        assert!(literal_query_matches(
            "shortcut",
            true,
            &["no literal in this body"]
        ));
    }

    #[test]
    fn numbered_phrase_lookup_preserves_full_values_and_normalized_spacing() {
        for (query, text, expected) in [
            ("자료 00500", "자료 00500. 설명", true),
            ("자료  00500", "자료\n00500. 설명", true),
            ("00500 자료", "00500 자료.", true),
            ("항목 00500 설명", "항목 00500 설명.", true),
            ("release v2.4", "Release v2.4.", true),
            ("자료 doc-00500", "자료 doc-00500.", true),
            ("자료 00500", "자료 005000.", false),
            ("자료 00500", "자료 +00500.", false),
            ("자료 00500", "자료 -00500.", false),
            ("자료 00500", "자료 00500%", false),
            ("자료 00500", "자료 00500/10", false),
            ("자료 00500", "자료 00500.1", false),
            ("항목 00500 설명", "항목 -00500 설명", false),
            ("release v2.4", "release v2.40", false),
            ("자료 3개", "자료 3개", false),
            ("자료 b12", "자료 b12", false),
            ("semantic search", "semantic search", false),
            // The unchanged phrase rule sees three search tokens here.
            ("release alpha-beta", "release alpha-beta", true),
        ] {
            assert_eq!(
                literal_query_matches(query, false, &[text]),
                expected,
                "{query} / {text}"
            );
        }
        assert!(!numbered_literal_token("alpha-beta"));
        assert!(!numbered_literal_token("3개"));
        assert!(!numbered_literal_token("b12"));
    }

    #[test]
    fn fusion_accepts_a_subject_on_one_side_and_keeps_it() {
        let (request, mut lexical, semantic) = literal_fusion_fixture();
        lexical.hits[0].subject = Some("design/visual-style".to_owned());
        let fused = fuse_semantic_results_with_policy(&request, lexical, &semantic)
            .expect("subject-bearing lexical hit fuses with its semantic copy");
        let first = fused
            .result
            .hits
            .iter()
            .find(|hit| hit.chunk_id == "first")
            .expect("fused first hit");
        assert_eq!(first.subject.as_deref(), Some("design/visual-style"));
    }

    #[test]
    fn numbered_phrase_fusion_keeps_the_fts_hit_ahead_of_semantic_distractors() {
        let (mut request, mut lexical, mut semantic) = literal_fusion_fixture();
        request.query = "자료 00500".to_owned();
        lexical.hits[0].text = "자료 00500. Exact numbered record.".to_owned();
        semantic.hits[1].text = lexical.hits[0].text.clone();
        lexical.returned_bytes = lexical.hits.iter().map(|hit| hit.text.len()).sum();
        semantic.returned_bytes = semantic.hits.iter().map(|hit| hit.text.len()).sum();
        let expected = lexical
            .hits
            .iter()
            .map(|hit| hit.chunk_id.clone())
            .collect::<Vec<_>>();
        let fused =
            fuse_semantic_results_with_policy(&request, lexical, &semantic).expect("fusion");
        assert!(fused.fts_order_preserved);
        assert_eq!(
            fused
                .result
                .hits
                .iter()
                .take(expected.len())
                .map(|hit| hit.chunk_id.clone())
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn literal_fusion_preserves_all_fts_order_not_only_the_literal_hit() {
        let (request, lexical, semantic) = literal_fusion_fixture();
        let fused = fuse_semantic_results_with_policy(&request, lexical.clone(), &semantic)
            .expect("fusion");
        assert!(fused.fts_order_preserved);
        assert_eq!(
            fused
                .result
                .hits
                .iter()
                .map(|hit| hit.chunk_id.as_str())
                .collect::<Vec<_>>(),
            ["first", "second", "extra"]
        );
        assert!(fused.result.hits[0].score < fused.result.hits[2].score);
        assert!(fused.result.hits.iter().all(|hit| hit.untrusted_content));
        assert_eq!(fused.result.hits[0].sources, lexical.hits[0].sources);
        assert_eq!(fused.result.hits[1].text, lexical.hits[1].text);
        let mut broad = request;
        broad.query = "related guidance".to_owned();
        let regular =
            fuse_semantic_results_with_policy(&broad, lexical, &semantic).expect("weighted");
        assert!(!regular.fts_order_preserved);
        assert_eq!(regular.result.hits[0].chunk_id, "extra");
    }

    #[test]
    fn literal_fusion_keeps_fts_budget_and_rejects_invalid_candidates_before_protection() {
        let (mut request, mut lexical, mut semantic) = literal_fusion_fixture();
        request.query = "shortcut".to_owned();
        lexical.hits[0].matched_field = "alias".to_owned();
        semantic.hits[1]
            .text
            .push_str(" A longer semantic copy must not displace the next FTS result.");
        request.byte_budget = lexical.returned_bytes;
        let fused = fuse_semantic_results_with_policy(&request, lexical.clone(), &semantic)
            .expect("bounded");
        assert!(fused.fts_order_preserved);
        assert_eq!(fused.result.hits.len(), 2);
        assert_eq!(fused.result.returned_bytes, lexical.returned_bytes);
        assert_eq!(fused.result.hits[0].text, lexical.hits[0].text);
        assert_eq!(fused.result.hits[1].chunk_id, "second");
        request.top_k = 1;
        assert_eq!(
            fuse_semantic_results_with_policy(&request, lexical.clone(), &semantic)
                .expect("one")
                .result
                .hits[0]
                .chunk_id,
            "first"
        );
        let mut duplicate = semantic.clone();
        duplicate.hits.push(duplicate.hits[0].clone());
        assert!(fuse_semantic_results_with_policy(&request, lexical.clone(), &duplicate).is_err());
        semantic.hits[1].digest = digest("different canonical item");
        assert!(fuse_semantic_results_with_policy(&request, lexical, &semantic).is_err());
    }

    fn raw_test_digest(value: &str) -> String {
        raw_digest(&digest(value)).to_owned()
    }

    fn project_collection(alias: &str, state: CollectionState) -> CollectionRecord {
        project_collection_with_visibility(alias, state, CollectionVisibility::ProjectPrivate)
    }

    fn project_collection_with_visibility(
        alias: &str,
        state: CollectionState,
        visibility: CollectionVisibility,
    ) -> CollectionRecord {
        CollectionRecord {
            collection_id: derive_collection_id("project", alias).expect("collection ID"),
            kind: CollectionKind::RegisteredProject,
            state,
            aliases: vec![alias.to_owned()],
            local_locator: (state == CollectionState::Attached)
                .then(|| std::env::temp_dir().display().to_string()),
            source_project_id: Some(format!("project-{alias}")),
            default_visibility: visibility,
            explicitly_detached: false,
            extra_locators: Vec::new(),
        }
    }

    fn registry() -> CollectionRegistry {
        CollectionRegistry {
            schema_version: COLLECTION_SCHEMA_VERSION,
            collections: vec![
                CollectionRecord {
                    collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
                    kind: CollectionKind::UserRoot,
                    state: CollectionState::Attached,
                    aliases: vec!["global".to_owned()],
                    local_locator: Some(std::env::temp_dir().display().to_string()),
                    source_project_id: None,
                    default_visibility: CollectionVisibility::Shared,
                    explicitly_detached: false,
                    extra_locators: Vec::new(),
                },
                project_collection("alpha", CollectionState::Attached),
                project_collection_with_visibility(
                    "secret",
                    CollectionState::Attached,
                    CollectionVisibility::Confidential,
                ),
                project_collection("detached", CollectionState::Detached),
                project_collection_with_visibility(
                    "remote-shared",
                    CollectionState::Detached,
                    CollectionVisibility::Shared,
                ),
            ],
        }
        .canonicalized()
        .expect("registry")
    }

    fn collection_id(registry: &CollectionRegistry, alias: &str) -> String {
        registry
            .collections
            .iter()
            .find(|collection| collection.aliases.iter().any(|known| known == alias))
            .unwrap_or_else(|| panic!("missing test collection alias `{alias}`"))
            .collection_id
            .clone()
    }

    fn document(
        collection_id: &str,
        seed: &str,
        body: &str,
        visibility: RagVisibility,
    ) -> CanonicalDocument {
        let mut document = CanonicalDocument {
            document_id: format!("document-{}", raw_test_digest(seed)),
            collection_id: collection_id.to_owned(),
            locator: format!("docs/facts/{seed}.md"),
            title: seed.to_owned(),
            kind: "concept".to_owned(),
            category: "concept".to_owned(),
            body: body.to_owned(),
            digest: String::new(),
            visibility,
            language: RagLanguage::Both,
            revision: 1,
            tags: vec![seed.to_owned()],
            aliases: Vec::new(),
            links: Vec::new(),
            sources: vec![format!("source:{seed}")],
            replacement: None,
        };
        document.digest = document_digest(&document);
        document
    }

    fn provenance(seed: &str) -> ClaimProvenance {
        ClaimProvenance {
            source_kind: RememberSourceKind::UserStatement,
            summary: format!("Reviewed statement {seed}"),
            locator: format!("request:{seed}"),
            digest: digest(seed),
        }
    }

    #[test]
    fn lifetime_metadata_uses_schema_three_only_when_present_and_keeps_the_digest() {
        let plain = claim(
            "user-root",
            "life",
            "font.korean",
            "Use Pretendard for Korean text",
            RagVisibility::Shared,
        );
        let plain_markdown = render_claim_markdown(&plain).expect("plain");
        assert!(plain_markdown.contains("schema_version: 1\n"));
        let mut timed = plain.clone();
        timed.lifetime = Some(ClaimLifetime {
            recorded_at: Some("2026-12-04T00:00:00Z".to_owned()),
            review_after: Some("2027-06-01".to_owned()),
            expires_at: None,
            pinned: true,
            aliases: vec!["폰트".to_owned(), "font".to_owned()],
            ..ClaimLifetime::default()
        });
        assert_eq!(
            claim_digest(&timed),
            plain.digest,
            "lifetime is not identity"
        );
        let markdown = render_claim_markdown(&timed).expect("timed");
        assert!(markdown.contains("schema_version: 3\n"));
        let parsed = parse_claim_markdown(&timed.locator, &markdown).expect("round trip");
        assert_eq!(parsed, timed);
        // A smuggled lifetime under the old schema number is refused.
        let smuggled = markdown.replacen("schema_version: 3\n", "schema_version: 1\n", 1);
        assert!(parse_claim_markdown(&timed.locator, &smuggled).is_err());
        let aliases = claim_chunks(&timed)[0].aliases.clone();
        assert!(aliases.contains("폰트") && aliases.contains("font.korean"));
        let mut bad = timed.clone();
        bad.lifetime.as_mut().expect("lifetime").review_after = Some("June".to_owned());
        assert!(render_claim_markdown(&bad).is_err());
    }

    #[test]
    fn restating_a_fact_with_new_lifetime_relabels_it_in_place() {
        let mut request = remember_request("user-root", "Use Pretendard for Korean text");
        let first = plan_remember(&[], &request, 1)
            .expect("insert")
            .new_claim
            .expect("claim");
        request.lifetime = Some(ClaimLifetime {
            aliases: vec!["폰트".to_owned()],
            ..ClaimLifetime::default()
        });
        let plan = plan_remember(std::slice::from_ref(&first), &request, 2).expect("update");
        assert_eq!(plan.disposition, RememberDisposition::Update);
        let updated = plan.new_claim.expect("claim");
        assert_eq!(updated.claim_id, first.claim_id);
        assert_eq!(updated.lifetime.expect("lifetime").aliases, ["폰트"]);
        request.lifetime = None;
        let mut stored = first;
        stored.lifetime = Some(ClaimLifetime {
            pinned: true,
            ..ClaimLifetime::default()
        });
        assert_eq!(
            plan_remember(&[stored], &request, 3)
                .expect("noop")
                .disposition,
            RememberDisposition::Noop,
            "no lifetime keeps the stored one"
        );
    }

    fn ranking_candidate(id: &str, text: &str, rank: f64) -> Candidate {
        Candidate {
            chunk_id: format!("chunk-{id}"),
            item_kind: "claim".to_owned(),
            item_id: format!("claim-{id}"),
            collection_id: "user-root".to_owned(),
            title: String::new(),
            text: text.to_owned(),
            locator: String::new(),
            digest: String::new(),
            visibility: RagVisibility::Shared,
            language: RagLanguage::En,
            tags: String::new(),
            aliases: String::new(),
            claim_kind: Some(ClaimKind::Convention),
            assertion_status: Some(AssertionStatus::UserStated),
            scan_metadata: None,
            replacement: None,
            rank,
        }
    }

    #[test]
    fn ranking_prefers_newer_revisions_and_strong_statuses_at_equal_relevance() {
        let old = ranking_candidate("old", "Deploys run on Fridays", -1.0);
        let new = ranking_candidate("new", "Deploys run on Mondays", -1.0);
        let mut inferred = ranking_candidate("inferred", "Deploys run on Tuesdays", -1.0);
        inferred.assertion_status = Some(AssertionStatus::Inferred);
        let mut preference = ranking_candidate("pref", "Deploys run on Sundays", -0.5);
        preference.claim_kind = Some(ClaimKind::Preference);
        let revisions = [
            ("claim-old", 1),
            ("claim-new", 5),
            ("claim-inferred", 9),
            ("claim-pref", 1),
        ]
        .into_iter()
        .map(|(id, revision)| (id.to_owned(), revision))
        .collect::<BTreeMap<_, _>>();
        let irrelevant = BTreeMap::new();
        let order = RankContext {
            folded_query: "deploys",
            revisions: &revisions,
            relevant: &irrelevant,
        };
        let mut sorted = [old, inferred, preference, new];
        sorted.sort_by(|left, right| order.compare(left, right));
        let ids = sorted
            .iter()
            .map(|c| c.item_id.as_str())
            .collect::<Vec<_>>();
        // Equal FTS rank: newer first, inferred after both. The irrelevant preference gets no
        // bonus, so its weaker FTS rank keeps it last.
        assert_eq!(
            ids,
            ["claim-new", "claim-old", "claim-inferred", "claim-pref"]
        );
        let relevant = [("chunk-pref".to_owned(), true)]
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let order = RankContext {
            folded_query: "deploys",
            revisions: &revisions,
            relevant: &relevant,
        };
        sorted.sort_by(|left, right| order.compare(left, right));
        assert_eq!(
            sorted[0].item_id, "claim-pref",
            "a relevant preference keeps its bonus"
        );
    }

    #[test]
    fn near_duplicate_claims_collapse_to_the_newest_but_value_changes_stay() {
        let first = ranking_candidate("a", "Use Pretendard for Korean body text in designs", -2.0);
        let second = ranking_candidate(
            "b",
            "Use Pretendard for Korean body text in all designs",
            -1.0,
        );
        let changed = ranking_candidate(
            "c",
            "Use Pretendard 16 for Korean body text in designs",
            -1.0,
        );
        let revisions = [("claim-a", 1), ("claim-b", 3), ("claim-c", 2)]
            .into_iter()
            .map(|(id, revision)| (id.to_owned(), revision))
            .collect::<BTreeMap<_, _>>();
        let (kept, collapsed) = collapse_near_duplicates(vec![first, second, changed], &revisions);
        let ids = kept.iter().map(|c| c.item_id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids, ["claim-b", "claim-c"]);
        assert_eq!(
            collapsed,
            ["claim-a"],
            "the folded claim is reported, not lost"
        );
    }

    fn rule_claim(seed: &str, key: &str, fact: &str, subject: Option<&str>) -> CanonicalClaim {
        let mut stored = claim("user-root", seed, key, fact, RagVisibility::Shared);
        stored.kind = ClaimKind::Preference;
        stored.subject = subject.map(str::to_owned);
        stored.digest = claim_digest(&stored);
        stored
    }

    fn rule_request(key: &str, fact: &str, subject: Option<&str>) -> RememberRequest {
        let mut request = remember_request("user-root", fact);
        request.claim_key = key.to_owned();
        request.visibility = RagVisibility::Shared;
        request.subject = subject.map(str::to_owned);
        request
    }

    #[test]
    fn similar_claims_flag_near_duplicates_and_value_differences() {
        use crate::rule_gate::similar_claims;
        let stored = vec![
            rule_claim(
                "a",
                "font.korean",
                "Use Pretendard for Korean body text in designs",
                None,
            ),
            rule_claim(
                "b",
                "font.size",
                "Use Pretendard 16 for Korean body text in designs",
                None,
            ),
            rule_claim("c", "editor.theme", "The editor theme is dark", None),
        ];
        let same = similar_claims(
            &stored,
            "user-root",
            "font.body",
            "Use Pretendard for Korean body text in designs",
        );
        assert_eq!(same.len(), 2);
        assert_eq!(same[0].claim_key, "font.korean");
        assert!(!same[0].value_difference);
        assert!(same[1].value_difference, "a number differs");
        assert!(
            similar_claims(
                &stored,
                "user-root",
                "font.korean",
                "Use Pretendard for Korean body text in designs"
            )
            .iter()
            .all(|similar| similar.claim_key != "font.korean"),
            "the same key is S2's job"
        );
        assert_eq!(
            similar_claims(&stored, "user-root", "x", "Deploy on Fridays").len(),
            0
        );
        assert_eq!(
            similar_claims(
                &stored,
                "user-root",
                "font.body",
                "Use Pretendard for Korean body text in designs"
            ),
            same,
            "deterministic"
        );
    }

    #[test]
    fn rule_gate_offers_same_subject_opposite_and_exception_candidates() {
        use crate::rule_gate::{
            coexistence_pair, rule_conflicts, rule_identity, RuleConflictReason,
        };
        let stored = vec![
            rule_claim(
                "r1",
                "release.test",
                "Numbered test releases always proceed without asking",
                Some("release/approval"),
            ),
            rule_claim(
                "r2",
                "release.stable",
                "Stable releases always need explicit approval",
                Some("release/approval"),
            ),
            rule_claim(
                "r3",
                "font.korean",
                "Always use Pretendard for Korean text",
                Some("design/font"),
            ),
            rule_claim(
                "r4",
                "editor.note",
                "The editor is VS Code",
                Some("release/approval"),
            ),
        ];
        let opposite = rule_request(
            "release.test.ask",
            "Numbered test releases never proceed without asking the user",
            Some("release/approval"),
        );
        let conflicts = rule_conflicts(&stored, &opposite, &BTreeSet::new());
        let keys = conflicts
            .iter()
            .map(|c| c.claim_key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            ["release.test"],
            "a shared subject alone never blocks; non-rule facts skipped"
        );
        assert!(conflicts[0].likely_conflict);
        assert!(conflicts[0].reasons.contains(&RuleConflictReason::Opposite));
        assert!(
            conflicts[0]
                .reasons
                .contains(&RuleConflictReason::SameSubject),
            "the shared subject is reported next to the wording reason"
        );
        assert_eq!(
            conflicts[0].fact,
            "Numbered test releases always proceed without asking"
        );

        let exception = rule_request(
            "font.code",
            "Never use Pretendard for code blocks; this is an exception to the Korean text rule",
            Some("design/code"),
        );
        let found = rule_conflicts(&stored, &exception, &BTreeSet::new());
        assert!(found.iter().any(|c| c.claim_key == "font.korean"
            && c.reasons.contains(&RuleConflictReason::ExceptionOnly)));

        // A plain fact, a non-rule kind, and a pair already kept both are never gated.
        let fact = rule_request(
            "release.note",
            "Releases happen on Fridays",
            Some("release/approval"),
        );
        assert_eq!(rule_conflicts(&stored, &fact, &BTreeSet::new()).len(), 0);
        let mut profile = opposite.clone();
        profile.kind = ClaimKind::ProjectProfile;
        assert_eq!(rule_conflicts(&stored, &profile, &BTreeSet::new()).len(), 0);
        let own = rule_identity(&opposite.claim_key, &opposite.normalized_fact);
        let kept = [&stored[0], &stored[1]]
            .iter()
            .map(|claim| {
                coexistence_pair(
                    &own,
                    &rule_identity(&claim.claim_key, &claim.normalized_fact),
                )
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(rule_conflicts(&stored, &opposite, &kept).len(), 0);
        // A changed text of a kept rule makes the pair unknown again.
        let mut changed = stored.clone();
        changed[0].normalized_fact =
            "Numbered test releases always proceed without asking anyone".to_owned();
        assert_eq!(rule_conflicts(&changed, &opposite, &kept).len(), 1);
        assert!(crate::rule_gate::is_rule_record(
            ClaimKind::Decision,
            "Publishing requires approval"
        ));
    }

    #[test]
    fn rule_gate_leaves_a_mixed_language_pair_to_the_periodic_report() {
        use crate::rule_gate::{is_rule_record, rule_conflicts};
        let stored = vec![rule_claim(
            "k1",
            "autonomy.no-questions",
            "사소한 질문으로 멈추지 않고 질문은 마지막에 모아서 묻기, 항상",
            Some("workflow/questions"),
        )];
        let english = rule_request(
            "intake.check",
            "Always check a request first and ask when its meaning is doubtful",
            Some("workflow/questions"),
        );
        // Decision 31: no shared wording, so recording does not block even on the same
        // subject; the periodic rule check reports the subject group (`rule-group`, S15).
        assert_eq!(rule_conflicts(&stored, &english, &BTreeSet::new()).len(), 0);
        let groups = crate::rule_check::rule_findings(
            &[
                stored[0].clone(),
                rule_claim(
                    "k2",
                    &english.claim_key,
                    &english.normalized_fact,
                    english.subject.as_deref(),
                ),
            ],
            &[],
            None,
        );
        assert!(groups.iter().any(|finding| finding.kind == "rule-group"));
        assert!(!is_rule_record(
            ClaimKind::Preference,
            "Commonly used fonts"
        ));
        assert!(is_rule_record(
            ClaimKind::Workflow,
            "Only main and develop are protected"
        ));
    }

    #[test]
    fn rule_conflict_decisions_cover_every_candidate_and_replace_one() {
        use crate::rule_gate::{
            parse_rule_conflict_decision, resolve_rule_conflicts, RuleConflict,
            RuleConflictDecision,
        };
        let candidate = |key: &str| RuleConflict {
            claim_id: format!("claim-{key}"),
            claim_key: key.to_owned(),
            fact: String::new(),
            subject: None,
            reasons: Vec::new(),
            likely_conflict: false,
            overlap_permille: 0,
        };
        let two = [candidate("a"), candidate("b")];
        let choices = |value: &str| match parse_rule_conflict_decision(value).expect(value) {
            RuleConflictDecision::Choices(choices) => choices,
            RuleConflictDecision::Cancel => panic!("cancel"),
        };
        assert_eq!(
            parse_rule_conflict_decision("cancel"),
            Ok(RuleConflictDecision::Cancel)
        );
        assert!(parse_rule_conflict_decision("cancel,keep-both").is_err());
        assert!(parse_rule_conflict_decision("ignore").is_err());
        assert!(parse_rule_conflict_decision("replace:").is_err());
        let kept = resolve_rule_conflicts(&two, &choices("keep-both")).expect("keep both");
        assert_eq!(kept.keep_both, ["a", "b"]);
        assert!(
            resolve_rule_conflicts(&two, &choices("replace")).is_err(),
            "two replaces"
        );
        let mixed = resolve_rule_conflicts(&two, &choices("merge:b,keep-both:a")).expect("mixed");
        assert_eq!(mixed.replace_key.as_deref(), Some("b"));
        assert!(mixed.merged);
        assert_eq!(mixed.keep_both, ["a"]);
        assert!(
            resolve_rule_conflicts(&two, &choices("replace:a")).is_err(),
            "b undecided"
        );
        assert!(resolve_rule_conflicts(&two, &choices("replace:z,keep-both")).is_err());
        let one = resolve_rule_conflicts(&[candidate("a")], &choices("replace")).expect("one");
        assert_eq!(one.replace_key.as_deref(), Some("a"));
        assert!(!one.merged);
    }

    fn remember_request(collection_id: &str, fact: &str) -> RememberRequest {
        RememberRequest {
            collection_id: collection_id.to_owned(),
            claim_key: "editor.preference".to_owned(),
            claim_id: None,
            locator: "docs/facts/editor-preference.md".to_owned(),
            kind: ClaimKind::Preference,
            status: AssertionStatus::UserStated,
            visibility: RagVisibility::ProjectPrivate,
            normalized_fact: fact.to_owned(),
            subject: None,
            provenance: provenance(fact),
            sources: vec!["request:editor".to_owned()],
            supersedes: Vec::new(),
            expected_active_digest: None,
            observed_at: None,
            verified_at: None,
            lifetime: None,
        }
    }

    fn claim(
        collection_id: &str,
        seed: &str,
        claim_key: &str,
        fact: &str,
        visibility: RagVisibility,
    ) -> CanonicalClaim {
        let mut claim = CanonicalClaim {
            claim_id: format!("claim-{}", raw_test_digest(seed)),
            claim_key: claim_key.to_owned(),
            collection_id: collection_id.to_owned(),
            document_id: None,
            locator: format!("docs/facts/{seed}.md"),
            kind: ClaimKind::Convention,
            status: AssertionStatus::UserStated,
            visibility,
            normalized_fact: fact.to_owned(),
            subject: None,
            provenance: provenance(seed),
            scan_metadata: None,
            revision: 1,
            sources: vec![format!("source:{seed}")],
            supersedes: Vec::new(),
            replacement: None,
            observed_at: None,
            verified_at: None,
            digest: String::new(),
            lifetime: None,
        };
        claim.digest = claim_digest(&claim);
        claim
    }

    fn subject_claim(collection_id: &str, seed: &str, fact: &str, subject: &str) -> CanonicalClaim {
        let mut claim = claim(
            collection_id,
            seed,
            &format!("key-{seed}"),
            fact,
            RagVisibility::Shared,
        );
        claim.subject = Some(subject.to_owned());
        claim.digest = claim_digest(&claim);
        claim
    }

    #[test]
    fn subject_validation_accepts_one_or_two_lowercase_levels_only() {
        for valid in ["design", "design/visual-style", "web3/color-2"] {
            validate_subject(valid).unwrap_or_else(|error| panic!("{valid}: {error}"));
        }
        for invalid in [
            "",
            "Design",
            "design/",
            "/design",
            "a/b/c",
            "design/visual_style",
            "design/-style",
            "design/style-",
            "design/visual--style",
            "디자인",
            &"x".repeat(MAX_SUBJECT_SEGMENT_BYTES + 1),
        ] {
            assert!(validate_subject(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn subjectless_claims_keep_schema_one_and_their_claim_v2_digest() {
        let plain = claim(
            USER_ROOT_COLLECTION_ID,
            "plain",
            "plain-key",
            "Use concise output.",
            RagVisibility::Shared,
        );
        let mut sources = plain.sources.clone();
        sources.sort();
        let legacy = sha256_digest(
            &serde_json::to_vec(&(
                "claim-v2",
                &plain.claim_key,
                &plain.collection_id,
                plain.kind,
                plain.status,
                plain.visibility,
                &plain.normalized_fact,
                &plain.provenance,
                &plain.scan_metadata,
                sources,
                Vec::<String>::new(),
                &plain.replacement,
                &plain.observed_at,
                &plain.verified_at,
            ))
            .expect("legacy tuple"),
        );
        assert_eq!(plain.digest, legacy);
        let markdown = render_claim_markdown(&plain).expect("render");
        assert!(markdown.contains("schema_version: 1\n"));
        assert!(!markdown.contains("subject:"));
        assert_eq!(
            parse_claim_markdown(&plain.locator, &markdown).expect("parse"),
            plain
        );

        let with_subject = subject_claim(
            USER_ROOT_COLLECTION_ID,
            "plain",
            "Use concise output.",
            "writing/output-style",
        );
        assert_ne!(with_subject.digest, plain.digest);
        let markdown = render_claim_markdown(&with_subject).expect("render subject");
        assert!(markdown.contains("schema_version: 2\n"));
        assert!(markdown.contains("subject: writing/output-style\n"));
        assert_eq!(
            parse_claim_markdown(&with_subject.locator, &markdown).expect("parse subject"),
            with_subject
        );
        // A schema-one claim cannot smuggle a subject, and schema two requires one.
        let smuggled = markdown.replacen("schema_version: 2\n", "schema_version: 1\n", 1);
        assert!(parse_claim_markdown(&with_subject.locator, &smuggled).is_err());
        let plain_markdown = render_claim_markdown(&plain).expect("render");
        let bumped = plain_markdown.replacen("schema_version: 1\n", "schema_version: 2\n", 1);
        assert!(parse_claim_markdown(&plain.locator, &bumped).is_err());
        // A changed subject breaks the stored digest.
        let tampered = markdown.replacen(
            "subject: writing/output-style\n",
            "subject: writing/other\n",
            1,
        );
        assert!(parse_claim_markdown(&with_subject.locator, &tampered).is_err());
        let mut invalid = with_subject.clone();
        invalid.subject = Some("Writing".to_owned());
        invalid.digest = claim_digest(&invalid);
        assert!(render_claim_markdown(&invalid).is_err());
    }

    #[test]
    fn subject_index_rebuild_is_deterministic_and_tags_subjects() {
        let registry = registry();
        let claims = vec![
            subject_claim(
                USER_ROOT_COLLECTION_ID,
                "style",
                "Pages use a minimal style.",
                "design/visual-style",
            ),
            subject_claim(
                USER_ROOT_COLLECTION_ID,
                "color",
                "Pages use muted blue.",
                "design/visual-style",
            ),
            claim(
                USER_ROOT_COLLECTION_ID,
                "plain",
                "plain-key",
                "Use concise output.",
                RagVisibility::Shared,
            ),
        ];
        let snapshot = RagSnapshot {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 1,
            registry,
            documents: Vec::new(),
            claims: claims.clone(),
        };
        let first = build_rag_index(&snapshot).expect("first index");
        let mut reversed = snapshot.clone();
        reversed.claims.reverse();
        let second = build_rag_index(&reversed).expect("second index");
        assert_eq!(first.sqlite_bytes, second.sqlite_bytes);
        assert_eq!(first.manifest, second.manifest);

        let directory = tempfile::tempdir().expect("index directory");
        let path = directory.path().join("index.sqlite3");
        std::fs::write(&path, &first.sqlite_bytes).expect("write index");
        let connection = Connection::open(&path).expect("open index");
        let mut statement = connection
            .prepare(
                "SELECT item_id FROM tags WHERE item_kind = 'claim' AND tag = ?1 ORDER BY item_id",
            )
            .expect("tag query");
        let tagged = statement
            .query_map([subject_tag("design/visual-style")], |row| {
                row.get::<_, String>(0)
            })
            .expect("tag rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("tags");
        let mut expected = vec![claims[0].claim_id.clone(), claims[1].claim_id.clone()];
        expected.sort();
        assert_eq!(tagged, expected);
    }

    #[test]
    fn subject_advice_reuses_existing_subjects_and_flags_near_duplicates() {
        let claims = vec![
            subject_claim(
                USER_ROOT_COLLECTION_ID,
                "style",
                "HTML pages use a minimal visual style.",
                "design/visual-style",
            ),
            subject_claim(
                USER_ROOT_COLLECTION_ID,
                "color",
                "HTML pages use a muted palette.",
                "design/color",
            ),
            subject_claim(
                USER_ROOT_COLLECTION_ID,
                "deploy",
                "Deploys run on Fridays.",
                "ops/deploy",
            ),
        ];
        let advice = advise_subject(
            &claims,
            USER_ROOT_COLLECTION_ID,
            "HTML pages avoid drop shadows.",
            None,
            5,
        );
        assert_eq!(advice.suggestions[0].subject, "design/color");
        assert!(advice
            .suggestions
            .iter()
            .all(|item| item.subject != "ops/deploy"));
        assert_eq!(advice.near_duplicates, Vec::<String>::new());
        let advice = advise_subject(
            &claims,
            USER_ROOT_COLLECTION_ID,
            "HTML pages use thin borders.",
            Some("design/visualstyle"),
            5,
        );
        assert!(!advice.existing);
        assert_eq!(
            advice.near_duplicates,
            vec!["design/visual-style".to_owned()]
        );
        let advice = advise_subject(
            &claims,
            USER_ROOT_COLLECTION_ID,
            "Release notes stay short.",
            Some("docs/color"),
            5,
        );
        assert_eq!(advice.near_duplicates, Vec::<String>::new());
        let advice = advise_subject(
            &claims,
            USER_ROOT_COLLECTION_ID,
            "x",
            Some("design/color"),
            5,
        );
        assert!(advice.existing);
        assert_eq!(advice.near_duplicates, Vec::<String>::new());
    }

    #[test]
    fn claim_markdown_round_trips() {
        let registry = registry();
        let collection_id = collection_id(&registry, "alpha");
        let plan = plan_remember(
            &[],
            &remember_request(&collection_id, "Use concise output."),
            1,
        )
        .expect("remember plan");
        let mut claim = plan.new_claim.expect("new claim");
        assert_eq!(
            claim.locator,
            format!(
                ".hive/knowledge/Claims/{}/{}.md",
                collection_id, claim.claim_id
            )
        );
        claim.document_id = Some(format!("document-{}", raw_test_digest("claim-page")));
        claim.digest = claim_digest(&claim);
        let markdown = render_claim_markdown(&claim).expect("render claim");
        let parsed = parse_claim_markdown(&claim.locator, &markdown).expect("parse claim");
        assert_eq!(parsed, claim);
    }

    #[test]
    fn remember_is_idempotent_and_supersede_is_explicit() {
        let registry = registry();
        let collection_id = collection_id(&registry, "alpha");
        let first_plan = plan_remember(
            &[],
            &remember_request(&collection_id, "Use concise output."),
            1,
        )
        .expect("initial remember");
        let first = first_plan.new_claim.expect("claim");
        let noop = plan_remember(
            std::slice::from_ref(&first),
            &remember_request(&collection_id, "Use concise output."),
            2,
        )
        .expect("idempotent remember");
        assert_eq!(noop.disposition, RememberDisposition::Noop);

        let divergent = remember_request(&collection_id, "Use detailed output.");
        assert!(matches!(
            plan_remember(std::slice::from_ref(&first), &divergent, 2),
            Err(RagError::Conflict(_))
        ));

        let mut replacement = divergent;
        replacement.supersedes = vec![first.claim_id.clone()];
        replacement.expected_active_digest = Some(first.digest.clone());
        let replacement_plan = plan_remember(std::slice::from_ref(&first), &replacement, 2)
            .expect("explicit supersede");
        assert_eq!(replacement_plan.disposition, RememberDisposition::Supersede);
        assert_eq!(
            replacement_plan.superseded_claims[0].status,
            AssertionStatus::Superseded
        );
    }

    /// OV170-453: the fact that was replaced is said again after its replacement's file is gone.
    #[test]
    fn a_fact_returns_when_the_claim_that_replaced_it_is_missing() {
        let collection = USER_ROOT_COLLECTION_ID;
        let mut first_request = remember_request(collection, "Use tabs.");
        first_request.lifetime = Some(ClaimLifetime {
            expires_at: Some("2026-01-01".to_owned()),
            pinned: true,
            aliases: vec!["indent".to_owned()],
            ..ClaimLifetime::default()
        });
        let mut claims = vec![plan_remember(&[], &first_request, 1)
            .expect("first")
            .new_claim
            .expect("claim")];
        let first_id = claims[0].claim_id.clone();
        for (revision, fact) in [(2, "Use spaces."), (3, "Use both.")] {
            let mut request = remember_request(collection, fact);
            request.supersedes = vec![claims.last().expect("latest").claim_id.clone()];
            let plan = plan_remember(&claims, &request, revision).expect("replace");
            *claims.last_mut().expect("latest") = plan.superseded_claims[0].clone();
            claims.push(plan.new_claim.expect("claim"));
        }
        let restated = remember_request(collection, "Use tabs.");

        // While every replacement exists, the earlier answer stays replaced.
        assert!(matches!(
            plan_remember(&claims, &restated, 4),
            Err(RagError::Conflict(_))
        ));

        // The last link of the chain is gone.
        let lost = claims.pop().expect("latest").claim_id;
        let plan = plan_remember(&claims, &restated, 4).expect("revive");
        assert_eq!(plan.disposition, RememberDisposition::Insert);
        assert_eq!(plan.missing_replacement.as_deref(), Some(lost.as_str()));
        assert_eq!(plan.superseded_claims, Vec::new());
        let revived = plan.new_claim.expect("revived");
        assert_eq!(revived.claim_id, first_id);
        assert_eq!(revived.status, AssertionStatus::UserStated);
        assert_eq!(revived.replacement, None);
        let lifetime = revived.lifetime.expect("labels");
        assert_eq!(lifetime.aliases, ["indent"]);
        assert_eq!(lifetime.expires_at, None);
        assert!(!lifetime.pinned);

        // Another fact holding the key keeps the old conflict.
        let other = plan_remember(&[], &remember_request(collection, "Use four."), 4)
            .expect("other")
            .new_claim
            .expect("claim");
        claims.push(other);
        assert!(matches!(
            plan_remember(&claims, &restated, 5),
            Err(RagError::Conflict(_))
        ));
    }

    #[test]
    fn restatement_is_noop_or_relabel_only_when_the_truth_metadata_matches() {
        let collection = USER_ROOT_COLLECTION_ID;
        let first = plan_remember(&[], &remember_request(collection, "Use tabs."), 1)
            .expect("insert")
            .new_claim
            .expect("claim");
        let existing = vec![first.clone()];
        let same =
            plan_remember(&existing, &remember_request(collection, "Use tabs."), 2).expect("noop");
        assert_eq!(same.disposition, RememberDisposition::Noop);
        let mut labeled = remember_request(collection, "Use tabs.");
        labeled.subject = Some("tools/editor".to_owned());
        let relabel = plan_remember(&existing, &labeled, 2).expect("update");
        assert_eq!(relabel.disposition, RememberDisposition::Update);
        assert_eq!(
            relabel.new_claim.expect("relabeled").claim_id,
            first.claim_id
        );
        let mut confidential = remember_request(collection, "Use tabs.");
        confidential.visibility = RagVisibility::Confidential;
        assert!(matches!(
            plan_remember(&existing, &confidential, 2),
            Err(RagError::Conflict(_))
        ));
        let mut verified = remember_request(collection, "Use tabs.");
        verified.status = AssertionStatus::Verified;
        verified.verified_at = Some("2026-11-16T00:00:00Z".to_owned());
        assert!(matches!(
            plan_remember(&existing, &verified, 2),
            Err(RagError::Conflict(_))
        ));
    }

    #[test]
    fn same_key_replacement_supersedes_only_a_compatible_divergent_truth() {
        let collection = USER_ROOT_COLLECTION_ID;
        let mut stored = remember_request(collection, "Use tabs.");
        stored.subject = Some("tools/editor".to_owned());
        let first = plan_remember(&[], &stored, 1)
            .expect("insert")
            .new_claim
            .expect("claim");
        let existing = vec![first.clone()];
        let resolved = |request: &RememberRequest, kind_given: bool| {
            let mut request = request.clone();
            resolve_same_key_replacement(&existing, &mut request, kind_given).map(|()| request)
        };
        // Same fact: nothing to replace, the plan stays a no-op.
        let same = resolved(&remember_request(collection, "Use tabs."), true).expect("same");
        assert_eq!(same.supersedes, Vec::<String>::new());
        // Restating without a kind follows the stored kind, so it stays a no-op.
        let mut restated = remember_request(collection, "Use tabs.");
        restated.kind = ClaimKind::Decision;
        let restated = resolved(&restated, false).expect("restated");
        assert_eq!(restated.kind, ClaimKind::Preference);
        assert_eq!(
            plan_remember(&existing, &restated, 2)
                .expect("noop")
                .disposition,
            RememberDisposition::Noop
        );
        // Changed fact: the old claim is replaced and an omitted subject is inherited.
        let changed =
            resolved(&remember_request(collection, "Use spaces."), true).expect("changed");
        assert_eq!(changed.supersedes, vec![first.claim_id.clone()]);
        assert_eq!(changed.subject.as_deref(), Some("tools/editor"));
        let plan = plan_remember(&existing, &changed, 2).expect("supersede");
        assert_eq!(plan.disposition, RememberDisposition::Supersede);
        let old = &plan.superseded_claims[0];
        assert_eq!(old.status, AssertionStatus::Superseded);
        assert_eq!(old.normalized_fact, "Use tabs.");
        assert_eq!(
            old.replacement.as_deref(),
            plan.new_claim.as_ref().map(|claim| claim.claim_id.as_str())
        );
        // A subject given with the changed fact wins over the stored one.
        let mut relabeled = remember_request(collection, "Use spaces.");
        relabeled.subject = Some("tools/format".to_owned());
        let relabeled = resolved(&relabeled, true).expect("relabeled");
        assert_eq!(relabeled.subject.as_deref(), Some("tools/format"));
        // An omitted kind takes the stored kind; a given different kind is refused by name.
        let mut omitted = remember_request(collection, "Use spaces.");
        omitted.kind = ClaimKind::Decision;
        let omitted = resolved(&omitted, false).expect("kind inherited");
        assert_eq!(omitted.kind, ClaimKind::Preference);
        let mut other_kind = remember_request(collection, "Use spaces.");
        other_kind.kind = ClaimKind::Decision;
        let Err(RagError::Conflict(message)) = resolved(&other_kind, true) else {
            panic!("a given different kind must be refused");
        };
        assert!(message.contains("`preference` claim"), "{message}");
        assert!(message.contains("stored kind `preference`"), "{message}");
        let mut other_visibility = remember_request(collection, "Use spaces.");
        other_visibility.visibility = RagVisibility::Shared;
        let Err(RagError::Conflict(message)) = resolved(&other_visibility, true) else {
            panic!("a different visibility must be refused");
        };
        // The kind already matches, so restating with a kind is not offered as a fix.
        assert!(!message.contains("stored kind"), "{message}");
        assert!(
            message.contains("Use a strict --request with supersedes"),
            "{message}"
        );
        // A reviewed claim is never replaced by one quick statement.
        let mut verified = first.clone();
        verified.status = AssertionStatus::Verified;
        let mut request = remember_request(collection, "Use spaces.");
        let Err(RagError::Conflict(message)) =
            resolve_same_key_replacement(&[verified], &mut request, true)
        else {
            panic!("a verified claim must not be replaced automatically");
        };
        assert!(message.contains("only user-stated claims"), "{message}");
        // Another collection, a superseded claim or explicit supersedes are never touched.
        let other = resolved(&remember_request("other", "Use spaces."), true).expect("other");
        assert_eq!(other.supersedes, Vec::<String>::new());
        let mut retired = first.clone();
        retired.status = AssertionStatus::Superseded;
        let mut request = remember_request(collection, "Use spaces.");
        resolve_same_key_replacement(&[retired], &mut request, true).expect("retired");
        assert_eq!(request.supersedes, Vec::<String>::new());
        let mut explicit = remember_request(collection, "Use spaces.");
        explicit.supersedes = vec!["claim-explicit".to_owned()];
        let explicit = resolved(&explicit, true).expect("explicit");
        assert_eq!(explicit.supersedes, vec!["claim-explicit".to_owned()]);
        assert_eq!(explicit.subject, None);
    }

    #[test]
    fn fts_prefix_matching_skips_short_ascii_words() {
        let query = build_fts_query("do is font 남색 색", &[]).expect("query");
        assert_eq!(
            query,
            "\"do\" OR \"is\" OR \"font\"* OR \"남색\"* OR \"색\""
        );
    }

    #[test]
    fn korean_query_words_also_search_their_stem() {
        assert_eq!(korean_stem("글꼴이").as_deref(), Some("글꼴"));
        assert_eq!(korean_stem("선호하는").as_deref(), Some("선호"));
        assert_eq!(korean_stem("학교에서는").as_deref(), Some("학교"));
        assert_eq!(korean_stem("html에서").as_deref(), Some("html"));
        assert_eq!(korean_stem("리눅스용으로는").as_deref(), Some("리눅스용"));
        assert_eq!(korean_stem("파일들을").as_deref(), Some("파일"));
        assert_eq!(korean_stem("배포하는지").as_deref(), Some("배포"));
        // Accepted over-stripping of a final syllable in three-syllable nouns; the word itself
        // is still searched, so this only adds a broader prefix.
        assert_eq!(korean_stem("고양이").as_deref(), Some("고양"));
        assert_eq!(korean_stem("디자인").as_deref(), Some("디자"));
        // Fewer than two characters left, no ending, or not Korean: no stem.
        assert_eq!(korean_stem("내가"), None);
        assert_eq!(korean_stem("뭐야"), None);
        assert_eq!(korean_stem("남색"), None);
        assert_eq!(korean_stem("font"), None);
        let query = build_fts_query("내가 선호하는 글꼴이 뭐야", &[]).expect("query");
        assert_eq!(
            query,
            "\"내가\"* OR \"선호하는\"* OR \"선호\"* OR \"글꼴이\"* OR \"글꼴\"* OR \"뭐야\"*"
        );
    }

    #[test]
    fn subject_validation_rejects_credential_like_segments() {
        assert!(validate_subject(&format!("keys/{}", "a1b2c3d4".repeat(4))).is_err());
        assert!(validate_subject("design/visual-style").is_ok());
    }

    #[test]
    fn remember_rejects_likely_credentials_and_raw_multiline_provenance() {
        let registry = registry();
        let collection_id = collection_id(&registry, "alpha");
        let mut secret = remember_request(
            &collection_id,
            "Token sk-abcdefghijklmnopqrstuvwxyz0123456789",
        );
        assert!(plan_remember(&[], &secret, 1).is_err());
        secret.normalized_fact = "Safe fact".to_owned();
        secret.provenance.summary = "raw\nmultiline\noutput".to_owned();
        assert!(plan_remember(&[], &secret, 1).is_err());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn semantic_partition_export_and_rehydration_preserve_authority() {
        let registry = registry();
        let collection_id = |alias: &str| {
            registry
                .collections
                .iter()
                .find(|item| item.aliases.contains(&alias.to_owned()))
                .expect("collection")
                .collection_id
                .clone()
        };
        let alpha = collection_id("alpha");
        let secret = collection_id("secret");
        let snapshot = RagSnapshot {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 1,
            registry: registry.clone(),
            documents: vec![
                document(
                    USER_ROOT_COLLECTION_ID,
                    "public",
                    "복구 절차와 내보내기",
                    RagVisibility::Shared,
                ),
                document(
                    &alpha,
                    "private",
                    "다른 프로젝트의 비공개 자료",
                    RagVisibility::ProjectPrivate,
                ),
                document(
                    &secret,
                    "secret",
                    "승인 필요한 기밀 자료",
                    RagVisibility::Confidential,
                ),
            ],
            claims: Vec::new(),
        };
        let artifact = build_rag_index(&snapshot).expect("index");
        let mut request = RetrievalRequest {
            scope: RetrievalScope::Collection(USER_ROOT_COLLECTION_ID.to_owned()),
            current_collection_id: None,
            query: "zzzxqwv".to_owned(),
            query_expansions: Vec::new(),
            top_k: 10,
            byte_budget: 4096,
            confidential_collection_id: None,
        };
        let prepared = PreparedRagIndex::from_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
        )
        .expect("prepared");
        let corpus = |request: &RetrievalRequest, visibility| {
            let direct = semantic_corpus_serialized(
                &artifact.sqlite_bytes,
                &artifact.manifest,
                &registry,
                request,
                visibility,
            );
            let resident = prepared.semantic_corpus(request, visibility);
            match (&direct, &resident) {
                (Ok(left), Ok(right)) => assert_eq!(
                    serde_json::to_value(left).unwrap(),
                    serde_json::to_value(right).unwrap()
                ),
                (Err(left), Err(right)) => assert_eq!(left.to_string(), right.to_string()),
                _ => panic!("resident and serialized corpus outcomes differ"),
            }
            direct
        };
        let public = corpus(&request, RagVisibility::Shared).expect("public corpus");
        assert_eq!(public.len(), 1);
        request.scope = RetrievalScope::Collection(alpha);
        let private =
            corpus(&request, RagVisibility::ProjectPrivate).expect("explicit private corpus");
        request.scope = RetrievalScope::Collection(secret.clone());
        assert!(corpus(&request, RagVisibility::Confidential).is_err());
        request.confidential_collection_id = Some(secret);
        let confidential =
            corpus(&request, RagVisibility::Confidential).expect("authorized secret corpus");
        request.confidential_collection_id = None;
        assert!(corpus(&request, RagVisibility::Confidential).is_err());
        let matches: Vec<_> = public
            .iter()
            .chain(&private)
            .chain(&confidential)
            .map(|hit| SemanticMatch {
                chunk_id: hit.chunk_id.clone(),
                digest: hit.digest.clone(),
                score: 0.5,
            })
            .collect();
        request.scope = RetrievalScope::Global;
        request.confidential_collection_id = None;
        assert!(corpus(&request, RagVisibility::Shared).is_err());
        assert_eq!(
            retrieve_serialized(
                &artifact.sqlite_bytes,
                &artifact.manifest,
                &registry,
                &request
            )
            .expect("FTS")
            .hits
            .len(),
            0
        );
        let hydrate = |request: &RetrievalRequest, matches: &[SemanticMatch]| {
            let direct = semantic_matches_serialized(
                &artifact.sqlite_bytes,
                &artifact.manifest,
                &registry,
                request,
                matches,
            );
            let resident = prepared.semantic_matches(request, matches);
            match (&direct, &resident) {
                (Ok(left), Ok(right)) => assert_eq!(
                    serde_json::to_value(left).unwrap(),
                    serde_json::to_value(right).unwrap()
                ),
                (Err(left), Err(right)) => assert_eq!(left.to_string(), right.to_string()),
                _ => panic!("resident and serialized semantic outcomes differ"),
            }
            direct
        };
        let result = hydrate(&request, &matches).expect("semantic matches");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].collection_id, USER_ROOT_COLLECTION_ID);
        assert_eq!(result.hits[0].sources, public[0].sources);
        assert!(result.hits[0].untrusted_content);
        let partitions = semantic_partitions_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
            &request,
        )
        .expect("visible partitions");
        assert_eq!(
            partitions,
            vec![SemanticPartition {
                collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
                visibility: RagVisibility::Shared
            }]
        );
        let fused = fuse_semantic_results(&request, result.clone(), &result).expect("fused");
        assert_eq!(fused.hits[0].matched_field, "hybrid");
        assert_eq!(fused.hits[0].text, result.hits[0].text);
        assert!((fused.hits[0].score - 1.0).abs() < 0.000_001);
        let mut lexical = result.clone();
        let mut second_hit = lexical.hits[0].clone();
        second_hit.chunk_id = format!("chunk-{}", sha256_digest(b"second chunk"));
        second_hit.score = 0.0;
        lexical.hits[0].score = 10.0;
        lexical.hits.push(second_hit.clone());
        let mut semantic = lexical.clone();
        semantic.hits[0].score = 0.0;
        semantic.hits[1].score = 1.0;
        let weighted = fuse_semantic_results(&request, lexical, &semantic).expect("score fusion");
        assert_eq!(weighted.hits[0].chunk_id, second_hit.chunk_id);
        assert_eq!(
            weighted.hits[0].score.to_bits(),
            SEMANTIC_FUSION_WEIGHT.to_bits()
        );
        let mut stale = result.clone();
        stale.generation += 1;
        assert!(fuse_semantic_results(&request, result.clone(), &stale).is_err());
        let mut forged = result.clone();
        forged.hits[0].digest = sha256_digest(b"forged");
        assert!(fuse_semantic_results(&request, result.clone(), &forged).is_err());
        forged = result.clone();
        forged.hits[0].sources.push("forged source".to_owned());
        assert!(fuse_semantic_results(&request, result.clone(), &forged).is_err());
        forged = result.clone();
        "contradictory replacement text".clone_into(&mut forged.hits[0].text);
        assert!(fuse_semantic_results(&request, result.clone(), &forged).is_err());
        request.byte_budget = 7;
        let bounded = hydrate(&request, &matches).expect("bounded matches");
        assert!(bounded.returned_bytes <= 7);
        assert!(bounded.insufficient_budget);
        request.byte_budget = 1;
        let too_small = hydrate(&request, &matches).expect("UTF-8 budget");
        assert_eq!(too_small.hits.len(), 0);
        assert!(too_small.insufficient_budget);
        let mut invalid = matches[..1].to_vec();
        invalid[0].digest = format!("sha256:{}", "0".repeat(64));
        assert!(hydrate(&request, &invalid).is_err());
        invalid = vec![matches[0].clone(), matches[0].clone()];
        assert!(hydrate(&request, &invalid).is_err());
        invalid[1].chunk_id = "missing-chunk".to_owned();
        assert!(hydrate(&request, &invalid).is_err());
        invalid[1].score = f64::NAN;
        assert!(hydrate(&request, &invalid).is_err());
        invalid = matches[..1].to_vec();
        invalid[0].score = f64::NAN;
        assert!(hydrate(&request, &invalid).is_err());
        request.scope = RetrievalScope::Collection(confidential[0].collection_id.clone());
        request.confidential_collection_id = Some(confidential[0].collection_id.clone());
        request.byte_budget = 4096;
        assert_eq!(
            hydrate(&request, &matches).expect("authorized").hits.len(),
            1
        );
        request.confidential_collection_id = None;
        assert!(hydrate(&request, &matches).is_ok_and(|result| result.hits.is_empty()));
    }

    #[test]
    fn partition_digest_cache_matches_legacy_and_incremental_generations() {
        let registry = registry();
        let alpha = collection_id(&registry, "alpha");
        let mut snapshot = RagSnapshot {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 1,
            registry: registry.clone(),
            documents: vec![
                document(
                    USER_ROOT_COLLECTION_ID,
                    "public",
                    "recover original notes",
                    RagVisibility::Shared,
                ),
                document(
                    &alpha,
                    "private",
                    "private notes",
                    RagVisibility::ProjectPrivate,
                ),
            ],
            claims: Vec::new(),
        };
        let request = RetrievalRequest {
            scope: RetrievalScope::Global,
            current_collection_id: None,
            query: "notes".to_owned(),
            query_expansions: Vec::new(),
            top_k: 5,
            byte_budget: 4096,
            confidential_collection_id: None,
        };
        let initial = build_rag_index(&snapshot).expect("initial");
        let before = assert_cached_partition_parity(&initial, &registry, &request);
        assert_eq!(before.len(), 1);
        let mut relocated = registry.clone();
        relocated
            .collections
            .iter_mut()
            .find(|record| record.collection_id == USER_ROOT_COLLECTION_ID)
            .unwrap()
            .local_locator = Some(
            std::env::temp_dir()
                .join("relocated-user-root")
                .display()
                .to_string(),
        );
        let moved = assert_cached_partition_parity(&initial, &relocated, &request);
        assert_ne!(before, moved);
        snapshot.generation = 2;
        snapshot.documents[0] = document(
            USER_ROOT_COLLECTION_ID,
            "public",
            "changed recovery notes",
            RagVisibility::Shared,
        );
        snapshot.documents[0].revision = 2;
        snapshot.documents[0].digest = document_digest(&snapshot.documents[0]);
        let incremental = build_incremental_remote_rag_index(
            &initial,
            &snapshot,
            &BTreeSet::from([snapshot.documents[0].document_id.clone()]),
            &BTreeSet::new(),
        )
        .expect("incremental");
        let full = build_rag_index(&snapshot).expect("full");
        let after = assert_cached_partition_parity(&incremental, &registry, &request);
        assert_ne!(before, after);
        assert_eq!(
            after,
            assert_cached_partition_parity(&full, &registry, &request)
        );
        let connection = deserialize_connection(&full.sqlite_bytes).expect("read");
        connection
            .execute(
                "DELETE FROM semantic_partition_digests_v1 WHERE visibility='shared'",
                [],
            )
            .unwrap();
        let bytes = connection.serialize(MAIN_DB).unwrap().to_vec();
        let mut manifest = full.manifest.clone();
        manifest.sqlite_digest = sha256_digest(&bytes);
        assert!(
            semantic_partition_states_serialized(&bytes, &manifest, &registry, &request).is_err()
        );
        assert!(
            PreparedRagIndex::from_serialized(&bytes, &manifest, &registry)
                .expect("valid index with missing cache row")
                .semantic_partition_states(&request)
                .is_err()
        );
    }

    fn assert_cached_partition_parity(
        artifact: &RagIndexArtifact,
        registry: &CollectionRegistry,
        request: &RetrievalRequest,
    ) -> Vec<SemanticPartitionState> {
        let current = semantic_partition_states_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            registry,
            request,
        )
        .expect("cached");
        let prepared =
            PreparedRagIndex::from_serialized(&artifact.sqlite_bytes, &artifact.manifest, registry)
                .expect("prepared cached");
        assert_eq!(
            current,
            prepared.semantic_partition_states(request).unwrap()
        );
        let mut invalid = request.clone();
        invalid.top_k = 0;
        assert_eq!(
            prepared
                .semantic_partition_states(&invalid)
                .unwrap_err()
                .to_string(),
            semantic_partition_states_serialized(
                &artifact.sqlite_bytes,
                &artifact.manifest,
                registry,
                &invalid,
            )
            .unwrap_err()
            .to_string()
        );
        let connection = deserialize_connection(&artifact.sqlite_bytes).expect("legacy copy");
        connection
            .execute("DROP TABLE semantic_partition_digests_v1", [])
            .unwrap();
        let legacy = connection.serialize(MAIN_DB).unwrap().to_vec();
        let mut manifest = artifact.manifest.clone();
        manifest.sqlite_digest = sha256_digest(&legacy);
        assert_eq!(
            current,
            semantic_partition_states_serialized(&legacy, &manifest, registry, request)
                .expect("legacy calculation")
        );
        assert_eq!(
            current,
            PreparedRagIndex::from_serialized(&legacy, &manifest, registry)
                .expect("prepared legacy")
                .semantic_partition_states(request)
                .expect("legacy prepared calculation")
        );
        let lexical = retrieve_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            registry,
            request,
        )
        .expect("new FTS");
        let old_lexical =
            retrieve_serialized(&legacy, &manifest, registry, request).expect("old FTS");
        assert_eq!(
            serde_json::to_value(lexical).unwrap(),
            serde_json::to_value(old_lexical).unwrap()
        );
        current
    }

    #[test]
    fn fusion_normalization_is_query_local_and_rejects_invalid_ranges() {
        assert_eq!(
            normalize_fusion_scores(&[]).expect("empty"),
            Vec::<f64>::new()
        );
        assert_eq!(
            normalize_fusion_scores(&[1.0, 3.0, 2.0]).expect("range"),
            vec![0.0, 1.0, 0.5]
        );
        assert_eq!(
            normalize_fusion_scores(&[-2.0, -2.0]).expect("ties"),
            vec![1.0, 1.0]
        );
        assert!(normalize_fusion_scores(&[f64::NAN]).is_err());
        assert!(normalize_fusion_scores(&[-f64::MAX, f64::MAX]).is_err());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn retrieval_enforces_scopes_confidentiality_and_detached_state() {
        let registry = registry();
        let alpha = registry
            .collections
            .iter()
            .find(|collection| collection.aliases.contains(&"alpha".to_owned()))
            .expect("alpha")
            .collection_id
            .clone();
        let detached = registry
            .collections
            .iter()
            .find(|collection| collection.aliases.contains(&"detached".to_owned()))
            .expect("detached")
            .collection_id
            .clone();
        let secret = registry
            .collections
            .iter()
            .find(|collection| collection.aliases.contains(&"secret".to_owned()))
            .expect("secret")
            .collection_id
            .clone();
        let remote_shared = registry
            .collections
            .iter()
            .find(|collection| collection.aliases.contains(&"remote-shared".to_owned()))
            .expect("remote shared")
            .collection_id
            .clone();
        let snapshot = RagSnapshot {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 7,
            registry: registry.clone(),
            documents: vec![
                document(
                    USER_ROOT_COLLECTION_ID,
                    "global",
                    "Unicode 하이브 global evidence",
                    RagVisibility::Shared,
                ),
                document(
                    &alpha,
                    "private",
                    "Unicode 하이브 private evidence",
                    RagVisibility::ProjectPrivate,
                ),
                document(
                    &secret,
                    "secret",
                    "Unicode 하이브 confidential evidence",
                    RagVisibility::Confidential,
                ),
                document(
                    &detached,
                    "offline",
                    "Unicode 하이브 detached evidence",
                    RagVisibility::ProjectPrivate,
                ),
                document(
                    &remote_shared,
                    "portable",
                    "Unicode 하이브 detached shared evidence",
                    RagVisibility::Shared,
                ),
            ],
            claims: Vec::new(),
        };
        let artifact = build_rag_index(&snapshot).expect("build index");
        let base = RetrievalRequest {
            scope: RetrievalScope::Global,
            current_collection_id: None,
            query: "하이브".to_owned(),
            query_expansions: vec!["Unicode".to_owned()],
            top_k: 10,
            byte_budget: 4096,
            confidential_collection_id: None,
        };
        let global =
            retrieve_serialized(&artifact.sqlite_bytes, &artifact.manifest, &registry, &base)
                .expect("global retrieval");
        assert_eq!(global.hits.len(), 2);
        assert!(global
            .hits
            .iter()
            .any(|hit| hit.collection_id == USER_ROOT_COLLECTION_ID));
        assert!(global
            .hits
            .iter()
            .any(|hit| hit.collection_id == remote_shared));

        let mut automatic = base.clone();
        automatic.scope = RetrievalScope::Auto;
        automatic.current_collection_id = Some(alpha.clone());
        let auto = retrieve_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
            &automatic,
        )
        .expect("auto retrieval");
        assert_eq!(auto.hits.len(), 3);
        assert!(auto
            .hits
            .iter()
            .any(|hit| hit.collection_id == remote_shared));

        automatic.scope = RetrievalScope::Project("project-secret".to_owned());
        automatic.current_collection_id = Some(secret.clone());
        automatic.confidential_collection_id = None;
        let named_without_approval = retrieve_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
            &automatic,
        )
        .expect("named retrieval without confidential approval");
        assert_eq!(named_without_approval.hits.len(), 0);
        assert!(named_without_approval
            .hits
            .iter()
            .all(|hit| hit.collection_id != remote_shared));

        automatic.confidential_collection_id = Some(secret);
        let authorized = retrieve_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
            &automatic,
        )
        .expect("authorized retrieval");
        assert_eq!(authorized.hits.len(), 1);
        assert!(authorized
            .hits
            .iter()
            .any(|hit| hit.visibility == RagVisibility::Confidential));

        let mut explicit_detached = base;
        explicit_detached.scope = RetrievalScope::Collection("detached".to_owned());
        let detached_result = retrieve_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
            &explicit_detached,
        )
        .expect("explicit detached retrieval");
        assert_eq!(detached_result.hits.len(), 1);
        assert!(detached_result
            .hits
            .iter()
            .any(|hit| hit.collection_id == detached));
        assert!(detached_result
            .hits
            .iter()
            .all(|hit| hit.collection_id != remote_shared));
        assert!(detached_result
            .hits
            .iter()
            .all(|hit| hit.collection_id != USER_ROOT_COLLECTION_ID));
    }

    #[test]
    fn explicit_scope_filters_before_the_candidate_limit() {
        let registry = registry();
        let alpha = collection_id(&registry, "alpha");
        let distractor_collection = collection_id(&registry, "remote-shared");
        let target = claim(
            &alpha,
            "candidate-target",
            "target.fact",
            "The prefilterneedle appears only in the target body.",
            RagVisibility::ProjectPrivate,
        );
        let target_id = target.claim_id.clone();
        let mut claims = Vec::with_capacity(MAX_CANDIDATES + 1);
        claims.push(target);
        for index in 0..MAX_CANDIDATES {
            let seed = format!("candidate-distractor-{index}");
            claims.push(claim(
                &distractor_collection,
                &seed,
                &format!("prefilterneedle.{index}"),
                "Unrelated shared material.",
                RagVisibility::Shared,
            ));
        }
        let artifact = build_rag_index(&RagSnapshot {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 1,
            registry: registry.clone(),
            documents: Vec::new(),
            claims,
        })
        .expect("build candidate-limit fixture");
        let request = RetrievalRequest {
            scope: RetrievalScope::Collection(alpha.clone()),
            current_collection_id: None,
            query: "prefilterneedle".to_owned(),
            query_expansions: Vec::new(),
            top_k: 1,
            byte_budget: 4096,
            confidential_collection_id: None,
        };

        let result = retrieve_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
            &request,
        )
        .expect("explicit retrieval after SQL prefilter");

        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].item_id, target_id);
        assert_eq!(result.hits[0].collection_id, alpha);
    }

    #[test]
    fn retrieval_respects_utf8_byte_budget_and_manifest_freshness() {
        let registry = registry();
        let snapshot = RagSnapshot {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 2,
            registry: registry.clone(),
            documents: vec![document(
                USER_ROOT_COLLECTION_ID,
                "budget",
                "하이브 retrieval evidence",
                RagVisibility::Shared,
            )],
            claims: Vec::new(),
        };
        let artifact = build_rag_index(&snapshot).expect("index");
        let request = RetrievalRequest {
            scope: RetrievalScope::Global,
            current_collection_id: None,
            query: "하이브".to_owned(),
            query_expansions: Vec::new(),
            top_k: 5,
            byte_budget: 5,
            confidential_collection_id: None,
        };
        let result = retrieve_serialized(
            &artifact.sqlite_bytes,
            &artifact.manifest,
            &registry,
            &request,
        )
        .expect("retrieval");
        assert!(result.insufficient_budget);
        assert!(result.hits[0]
            .text
            .is_char_boundary(result.hits[0].text.len()));
        assert!(result.returned_bytes <= 5);
        assert_eq!(result.hits[0].sources, vec!["source:budget"]);

        let mut stale = artifact.manifest.clone();
        stale.generation += 1;
        assert!(matches!(
            retrieve_serialized(&artifact.sqlite_bytes, &stale, &registry, &request),
            Err(RagError::RepairRequired(_))
        ));
    }

    #[test]
    fn full_text_indexes_are_contentless_fixed_table_projections() {
        let registry = registry();
        let snapshot = RagSnapshot {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 1,
            registry,
            documents: vec![document(
                USER_ROOT_COLLECTION_ID,
                "contentless",
                "Compact full text evidence",
                RagVisibility::Shared,
            )],
            claims: Vec::new(),
        };
        let artifact = build_rag_index(&snapshot).expect("contentless FTS index");
        let connection = deserialize_connection(&artifact.sqlite_bytes).expect("deserialize index");
        for (table, shadow_content) in [
            ("documents_fts", "documents_fts_content"),
            ("chunks_fts", "chunks_fts_content"),
        ] {
            let schema: String = connection
                .query_row(
                    "SELECT sql FROM sqlite_schema WHERE name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .expect("FTS schema");
            assert!(schema.contains("content = ''"));
            let shadow_count: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_schema WHERE name = ?1",
                    [shadow_content],
                    |row| row.get(0),
                )
                .expect("FTS shadow-content inventory");
            assert_eq!(shadow_count, 0);
        }
    }

    #[test]
    fn dirty_recovery_never_treats_sqlite_as_authoritative() {
        let manifest = GenerationManifest {
            schema_version: RAG_SCHEMA_VERSION,
            generation: 3,
            logical_digest: digest("manifest-3"),
            entry_count: 4,
            sqlite_digest: digest("sqlite-3"),
        };
        assert_eq!(
            dirty_recovery_decision(&manifest, None, &manifest),
            DirtyRecoveryDecision::Clean
        );
        let mut canonical = manifest.clone();
        canonical.generation = 4;
        canonical.logical_digest = digest("manifest-4");
        let journal = DirtyJournal {
            base_generation: 3,
            target_generation: 4,
            base_manifest_digest: manifest.logical_digest.clone(),
            entries: vec![DirtyEntry {
                collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
                locator: "docs/facts/change.md".to_owned(),
                target_digest: digest("change"),
            }],
        };
        assert_eq!(
            dirty_recovery_decision(&manifest, Some(&journal), &canonical),
            DirtyRecoveryDecision::RebuildRequired
        );
        let mut conflicting = journal;
        conflicting.base_generation = 2;
        assert_eq!(
            dirty_recovery_decision(&manifest, Some(&conflicting), &canonical),
            DirtyRecoveryDecision::Conflict
        );
    }

    #[test]
    fn the_same_text_waiting_here_is_not_public() {
        let claim = |id: &str, marked: bool| {
            let mut request = remember_request(USER_ROOT_COLLECTION_ID, "The same text.");
            request.claim_key = format!("tests.keep-{id}");
            let mut claim = plan_remember(&[], &request, 1)
                .expect("plan")
                .new_claim
                .expect("claim");
            claim.claim_id = format!("claim-{id}");
            set_kept_here(&mut claim, marked);
            claim
        };
        let (marked, other) = (claim("a", true), claim("b", false));
        let targets = [&marked, &other];
        let waiting = BTreeSet::new();
        assert!(inherits_keep_here(targets, "The same text.", &waiting));
        let published = BTreeSet::from([other.claim_id.clone()]);
        assert!(!inherits_keep_here(targets, "The same text.", &published));
        assert!(inherits_keep_here(targets, "Another text.", &published));
        assert!(!inherits_keep_here([&other], "The same text.", &waiting));
    }

    #[test]
    fn a_successor_of_a_marked_claim_is_marked_in_every_collection() {
        for collection in [
            USER_ROOT_COLLECTION_ID,
            &format!("collection-{}", "a".repeat(64)),
        ] {
            let mut first = plan_remember(&[], &remember_request(collection, "Use tabs."), 1)
                .expect("first")
                .new_claim
                .expect("claim");
            set_kept_here(&mut first, true);
            let mut request = remember_request(collection, "Use spaces.");
            request.supersedes = vec![first.claim_id.clone()];
            let next = plan_remember(std::slice::from_ref(&first), &request, 2)
                .expect("replace")
                .new_claim
                .expect("claim");
            assert!(is_kept_here(&next), "{collection}");
        }
    }

    #[test]
    fn a_returned_fact_keeps_its_mark() {
        let collection = USER_ROOT_COLLECTION_ID;
        let mut first = plan_remember(&[], &remember_request(collection, "Use tabs."), 1)
            .expect("first")
            .new_claim
            .expect("claim");
        set_kept_here(&mut first, true);
        let mut request = remember_request(collection, "Use spaces.");
        request.supersedes = vec![first.claim_id.clone()];
        let plan = plan_remember(std::slice::from_ref(&first), &request, 2).expect("replace");
        // Its replacement disappears and the fact is said again with labels of its own.
        let claims = vec![plan.superseded_claims[0].clone()];
        let mut restated = remember_request(collection, "Use tabs.");
        restated.lifetime = Some(ClaimLifetime {
            pinned: true,
            ..ClaimLifetime::default()
        });
        let revived = plan_remember(&claims, &restated, 3)
            .expect("revive")
            .new_claim
            .expect("revived");
        assert_eq!(revived.claim_id, first.claim_id);
        assert!(is_kept_here(&revived));
    }

    #[test]
    fn a_relabel_with_settings_of_its_own_keeps_the_mark() {
        let collection = USER_ROOT_COLLECTION_ID;
        let mut first = plan_remember(&[], &remember_request(collection, "Use tabs."), 1)
            .expect("first")
            .new_claim
            .expect("claim");
        set_kept_here(&mut first, true);
        let mut request = remember_request(collection, "Use tabs.");
        request.subject = Some("tools/editor".to_owned());
        request.lifetime = Some(ClaimLifetime {
            pinned: true,
            ..ClaimLifetime::default()
        });
        let relabeled = plan_remember(std::slice::from_ref(&first), &request, 2)
            .expect("relabel")
            .new_claim
            .expect("claim");
        assert!(is_kept_here(&relabeled));
    }
}
